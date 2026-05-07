import type React from "react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
} from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { api as defaultApi, type ApiClient } from "./ipc";
import { getInitialLocale, persistLocale, setDocumentLocale, t } from "./i18n";
import {
  createInitialState,
  getSystemTheme,
  hasStoredThemePreference,
  persistTheme,
  workbenchReducer,
} from "./store";
import {
  deriveAgentRunView,
  deriveRunTimeline,
  mergeAssistantTurns,
} from "./runView";
import type {
  AuthorizationLevel,
  FileEntry,
  FileReviewState,
  InspectorTab,
  PendingAttachment,
  ProviderSettingsInput,
  ProviderSettingsTestResult,
  ProviderSettingsSnapshot,
  ModelSettingsScope,
  LocaleMode,
  PermissionMode,
  RuntimeEvent,
  SessionSummary,
  ThemeMode,
} from "./types";
import { isConversationMessage } from "./components/chat/ChatMessage";
import {
  loadProjectRegistry,
  normalizeProjectPath,
  cleanDisplayPath,
  persistProjectRegistry,
  type ProjectRegistryEntry,
} from "./projectRegistry";
import {
  defaultListenRuntimeEvent,
  type ListenRuntimeEvent,
} from "./runtimeEvents";
import { findSessionById } from "./utils";

interface WorkbenchControllerOptions {
  api?: ApiClient;
  listenRuntimeEvent?: ListenRuntimeEvent;
}

export function useWorkbenchController({
  api = defaultApi,
  listenRuntimeEvent = defaultListenRuntimeEvent,
}: WorkbenchControllerOptions = {}) {
  const [state, dispatch] = useReducer(workbenchReducer, undefined, () =>
    createInitialState(),
  );
  const [composerValue, setComposerValue] = useState("");
  const [pendingAttachments, setPendingAttachments] = useState<
    PendingAttachment[]
  >([]);
  const [fileDraft, setFileDraft] = useState("");
  const [modelDraft, setModelDraft] = useState("");
  const [permissionDraft, setPermissionDraft] = useState<PermissionMode>("ask");
  const [authorizationDraft, setAuthorizationDraft] =
    useState<AuthorizationLevel>("auto");
  const [locale, setLocale] = useState<LocaleMode>(() => getInitialLocale());
  const [draftTask, setDraftTask] = useState(false);
  const [projectSwitcherOpen, setProjectSwitcherOpen] = useState(false);
  const [settingsPageOpen, setSettingsPageOpen] = useState(false);
  const [modelSettingsScope, setModelSettingsScope] =
    useState<ModelSettingsScope>("global");
  const [modelSettings, setModelSettings] =
    useState<ProviderSettingsSnapshot>();
  const [modelSettingsResult, setModelSettingsResult] = useState("");
  const [modelSettingsTestResult, setModelSettingsTestResult] =
    useState<ProviderSettingsTestResult>();
  const [submittingMessage, setSubmittingMessage] = useState(false);
  const [projectRegistry, setProjectRegistry] = useState<
    ProjectRegistryEntry[]
  >(() => loadProjectRegistry());
  const [selectedProjectPath, setSelectedProjectPath] = useState("");
  const [projectSessionsByPath, setProjectSessionsByPath] = useState<
    Record<string, SessionSummary[]>
  >({});
  const [sidebarExpanded, setSidebarExpanded] = useState<
    Record<string, boolean>
  >({});
  const [streamingText, setStreamingText] = useState("");
  const [runActive, setRunActive] = useState(false);
  const [displayedPermission, setDisplayedPermission] = useState<
    RuntimeEvent | undefined
  >();
  const [sidebarWidth, setSidebarWidth] = useState(260);
  const sidebarDragRef = useRef<{
    startX: number;
    startWidth: number;
    _nextWidth?: number;
  } | null>(null);
  const stateRef = useRef(state);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const chatScrollRef = useRef<HTMLDivElement>(null);
  const chatStickToBottomRef = useRef(true);
  const runView = useMemo(() => deriveAgentRunView(state), [state, locale]);
  const sessionHasActiveRun =
    state.app?.active_run ??
    ["running", "planning", "blocked"].includes(runView.status);
  const interactionBusy =
    state.busy || submittingMessage || sessionHasActiveRun;
  const timelineItems = useMemo(
    () => deriveRunTimeline(state.timeline),
    [state.timeline, locale],
  );
  const emptyRunView = useMemo(
    () => deriveAgentRunView({ messages: [], timeline: [] }),
    [locale],
  );
  const visibleMessages = useMemo(() => {
    if (draftTask) return [];
    const conversation = state.messages.filter(isConversationMessage);
    if (runActive) {
      let lastUserIdx = -1;
      for (let i = conversation.length - 1; i >= 0; i--) {
        if (conversation[i].role === "user") {
          lastUserIdx = i;
          break;
        }
      }
      if (lastUserIdx >= 0) {
        return conversation.slice(0, lastUserIdx + 1);
      }
      return [];
    }
    return mergeAssistantTurns(conversation);
  }, [draftTask, state.messages, runActive]);
  const visibleRunView = draftTask ? emptyRunView : runView;
  const visiblePlan = draftTask ? undefined : state.plan;
  const visibleTimelineItems = draftTask ? [] : timelineItems;
  const visiblePendingPermission = draftTask ? undefined : displayedPermission;
  const activeProjectPath = state.app?.project_path ?? "";
  const fileReview = useMemo<FileReviewState>(
    () => ({
      path: state.currentFile,
      draft: fileDraft,
      hash: state.fileHash,
      diff: state.diffText,
      dirty: state.currentFile.length > 0 && fileDraft !== state.fileContent,
      saving: state.busy,
      error: state.error.toLowerCase().includes("hash") ? state.error : "",
    }),
    [
      fileDraft,
      state.currentFile,
      state.diffText,
      state.fileContent,
      state.fileHash,
      state.busy,
      state.error,
    ],
  );

  useEffect(() => {
    stateRef.current = state;
  }, [state]);

  // Debounce the permission dialog by 100 ms so that auto-resolved permissions
  // (which emit request+resolved within a few ms) never cause a visible flicker.
  // Only genuine Ask-mode prompts — where the backend blocks for user input —
  // will still be present after the timer fires.
  useEffect(() => {
    const event = state.pendingPermission;
    if (!event) {
      setDisplayedPermission(undefined);
      return;
    }
    const id = window.setTimeout(() => {
      if (stateRef.current.pendingPermission === event) {
        setDisplayedPermission(event);
      }
    }, 100);
    return () => window.clearTimeout(id);
  }, [state.pendingPermission]);
  useEffect(() => {
    setDocumentLocale(locale);
  }, [locale]);
  useEffect(() => {
    document.documentElement.dataset.theme = state.theme;
    void syncNativeWindowTheme(state.theme);
  }, [state.theme]);
  useEffect(() => {
    if (
      hasStoredThemePreference() ||
      typeof window === "undefined" ||
      typeof window.matchMedia !== "function"
    ) {
      return;
    }
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const updateFromSystemTheme = () => {
      if (hasStoredThemePreference()) return;
      dispatch({ type: "set_theme", theme: getSystemTheme() });
    };
    updateFromSystemTheme();
    media.addEventListener("change", updateFromSystemTheme);
    return () => media.removeEventListener("change", updateFromSystemTheme);
  }, []);
  useEffect(() => {
    persistProjectRegistry(projectRegistry);
  }, [projectRegistry]);

  useEffect(() => {
    let unlisten: UnlistenFn | undefined;
    let disposed = false;
    void runAction(async () => {
      const [app, sessions, files, snapshot] = await Promise.all([
        api.getAppState(),
        api.listSessions(),
        api.listFiles("."),
        api.getSessionSnapshot(),
      ]);
      dispatch({
        type: "bootstrap",
        app,
        sessions,
        files,
        snapshot,
      });
      // Select the backend's startup project so the UI can function,
      // but do NOT register it in the sidebar — the sidebar should only
      // show projects the user deliberately opened.
      selectProject(app.project_path, sessions);
      await refreshKnownProjectSessions(
        app.project_path,
        sessions,
        projectRegistry,
      );
      setModelDraft(app.model);
      setPermissionDraft(app.permission_mode);
      setAuthorizationDraft(app.authorization_level);
      try {
        setModelSettings(await api.getProviderSettings("global"));
      } catch {
        // ignore
      }
      await refreshGitStatus();
      const nextUnlisten = await listenRuntimeEvent((event) => {
        handleRuntimeEvent(event.payload);
      });
      if (disposed) {
        nextUnlisten();
      } else {
        unlisten = nextUnlisten;
      }
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    setFileDraft(state.fileContent);
  }, [state.currentFile, state.fileContent]);

  const handleChatScroll = useCallback(
    (event: React.UIEvent<HTMLDivElement>) => {
      chatStickToBottomRef.current = isNearScrollBottom(event.currentTarget);
    },
    [],
  );

  useLayoutEffect(() => {
    const el = chatScrollRef.current;
    if (!el) return;
    if (!chatStickToBottomRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [visibleMessages, streamingText]);

  async function handleRuntimeEvent(event: RuntimeEvent) {
    // text_delta events are handled entirely by local streamingText state.
    // Dispatching them to the reducer creates a new state.timeline array on
    // every token (~20/s), causing the entire component tree to re-render.
    if (event.type === "text_delta") {
      const payload = event.payload as { text?: string };
      if (payload.text) setStreamingText((prev) => prev + payload.text);
      return;
    }
    dispatch({ type: "runtime_event", event });
    if (event.type === "run_started") {
      setSubmittingMessage(false);
      setRunActive(true);
      await refreshRuntimeState();
    }
    if (event.type === "permission_request") {
      setSubmittingMessage(false);
    }
    if (
      [
        "assistant_message_completed",
        "tool_result",
        "usage_updated",
        "checkpoint_created",
        "file_change",
      ].includes(event.type)
    ) {
      await refreshSnapshot();
    }
    if (event.type === "file_change") {
      await refreshFiles(stateRef.current.currentDirectory);
    }
    if (["error", "interrupted", "cancelled", "done"].includes(event.type)) {
      setRunActive(false);
      setStreamingText("");
      if (["error", "interrupted"].includes(event.type)) {
        await explainErrorFromEvent(event);
      }
      await refreshRuntimeState();
    }
  }

  async function runAction(action: () => Promise<unknown>) {
    dispatch({ type: "set_busy", busy: true });
    dispatch({ type: "clear_error" });
    try {
      await action();
    } catch (error) {
      dispatch({ type: "set_error", error });
      await explainError(error);
      const message = error instanceof Error ? error.message : String(error);
      if (message.toLowerCase().includes("hash")) {
        dispatch({
          type: "set_error",
          error: new Error(`${t("externalChange")} ${message}`),
        });
      }
    } finally {
      dispatch({ type: "set_busy", busy: false });
    }
  }

  async function explainError(error: unknown) {
    try {
      const text = error instanceof Error ? error.message : String(error);
      dispatch({
        type: "set_error_diagnostic",
        errorDiagnostic: await api.explainError(text),
      });
    } catch {
      dispatch({ type: "set_error_diagnostic", errorDiagnostic: undefined });
    }
  }

  async function explainErrorFromEvent(event: RuntimeEvent) {
    const payload = event.payload as { message?: string; error?: string };
    await explainError(payload.error ?? payload.message ?? event.type);
  }

  function isActiveRunError(error: unknown) {
    const message = error instanceof Error ? error.message : String(error);
    const lower = message.toLowerCase();
    return (
      lower.includes("active run") ||
      lower.includes("already has an active") ||
      lower.includes("already in progress")
    );
  }

  async function refreshSnapshot() {
    dispatch({
      type: "set_snapshot",
      snapshot: await api.getSessionSnapshot(),
    });
  }

  async function refreshRuntimeState() {
    const [app, snapshot] = await Promise.all([
      api.getAppState(),
      api.getSessionSnapshot(),
    ]);
    // Single atomic dispatch avoids two consecutive render passes.
    dispatch({ type: "set_runtime_state", app, snapshot });
  }

  async function refreshFiles(path = state.currentDirectory) {
    dispatch({
      type: "set_files",
      files: await api.listFiles(path),
      currentDirectory: path,
    });
  }

  /** Register a project in the sidebar + select it.
   *  Only call this when the USER explicitly opens or interacts with a project
   *  (folder picker, resume session, send message, agent action). */
  function rememberProject(
    path: string,
    sessions?: SessionSummary[],
    select = false,
  ) {
    if (!path) return;
    const displayPath = cleanDisplayPath(path);
    const norm = normalizeProjectPath(path);
    const entry = { path: displayPath, updatedAt: new Date().toISOString() };
    setProjectRegistry((current) => {
      const exists = current.some(
        (item) => normalizeProjectPath(item.path) === norm,
      );
      if (exists) {
        return current.map((item) =>
          normalizeProjectPath(item.path) === norm ? entry : item,
        );
      }
      return [entry, ...current].slice(0, 12);
    });
    if (sessions) {
      setProjectSessionsByPath((current) => ({
        ...current,
        [displayPath]: sessions,
      }));
    }
    if (select) {
      setSelectedProjectPath(displayPath);
    }
  }

  /** Select the active project and load its sessions WITHOUT registering it
   *  in the sidebar project list.  Used at bootstrap and when the backend
   *  project changes implicitly — the sidebar should only show projects the
   *  user deliberately opened. */
  function selectProject(path: string, sessions?: SessionSummary[]) {
    if (!path) return;
    const displayPath = cleanDisplayPath(path);
    setSelectedProjectPath(displayPath);
    if (sessions) {
      setProjectSessionsByPath((current) => ({
        ...current,
        [displayPath]: sessions,
      }));
    }
  }

  async function refreshKnownProjectSessions(
    activePath: string,
    activeSessions: SessionSummary[],
    knownProjects = projectRegistry,
  ) {
    // Deduplicate by normalized key — the same directory may appear with
    // different representations (UNC prefix, case, trailing slash).
    const seen = new Set<string>();
    const uniquePaths: string[] = [];
    const allRaw = [...knownProjects.map((p) => p.path), activePath].filter(
      Boolean,
    );
    for (const raw of allRaw) {
      const key = normalizeProjectPath(raw);
      if (!seen.has(key)) {
        seen.add(key);
        uniquePaths.push(cleanDisplayPath(raw));
      }
    }

    const entries = await Promise.all(
      uniquePaths.map(async (path) => {
        if (normalizeProjectPath(path) === normalizeProjectPath(activePath)) {
          return [path, activeSessions] as const;
        }
        try {
          return [path, await api.listProjectSessions(path)] as const;
        } catch {
          return undefined;
        }
      }),
    );
    // Replace entirely — stale keys from previous sessions are pruned.
    const next: Record<string, SessionSummary[]> = {};
    for (const entry of entries) {
      if (entry) {
        next[entry[0]] = entry[1];
      }
    }
    setProjectSessionsByPath(next);
  }

  async function activateProjectIfNeeded(projectPath?: string) {
    const targetPath =
      projectPath || selectedProjectPath || stateRef.current.app?.project_path;
    if (
      !targetPath ||
      normalizeProjectPath(targetPath) ===
        normalizeProjectPath(stateRef.current.app?.project_path ?? "")
    )
      return false;
    await api.openProject(targetPath);
    dispatch({ type: "clear_review_state" });
    return true;
  }

  async function resumeSession(id: string) {
    if (state.busy) return;
    setSettingsPageOpen(false);
    const session =
      findSessionById(projectSessionsByPath, id) ??
      state.sessions.find((item) => item.id === id);
    await runAction(async () => {
      await activateProjectIfNeeded(session?.project_path);
      await api.resumeSession(id);
      const [app, snapshot, sessions] = await Promise.all([
        api.getAppState(),
        api.getSessionSnapshot(),
        api.listSessions(),
      ]);
      dispatch({ type: "set_app", app });
      dispatch({ type: "set_snapshot", snapshot });
      dispatch({ type: "set_sessions", sessions });
      rememberProject(app.project_path, sessions, true);
      setModelDraft(app.model);
      setPermissionDraft(app.permission_mode);
      setDraftTask(false);
    });
  }

  async function deleteSession(id: string) {
    if (state.busy) return;
    await runAction(async () => {
      await api.deleteSession(id);
      const sessions = await api.listSessions();
      dispatch({ type: "set_sessions", sessions });
      setProjectSessionsByPath((current) => {
        const next = { ...current };
        for (const [path, list] of Object.entries(current)) {
          next[path] = list.filter((s) => s.id !== id);
        }
        return next;
      });
      if (stateRef.current.app?.current_session_id === id) {
        const app = await api.getAppState();
        dispatch({ type: "set_app", app });
      }
    });
  }

  function removeProject(path: string) {
    const norm = normalizeProjectPath(path);
    setProjectRegistry((current) =>
      current.filter((item) => normalizeProjectPath(item.path) !== norm),
    );
    setProjectSessionsByPath((current) => {
      const next: Record<string, SessionSummary[]> = {};
      for (const [key, sessions] of Object.entries(current)) {
        if (normalizeProjectPath(key) !== norm) {
          next[key] = sessions;
        }
      }
      return next;
    });
    if (normalizeProjectPath(selectedProjectPath) === norm) {
      setSelectedProjectPath("");
    }
  }

  async function openFile(file: FileEntry) {
    setSettingsPageOpen(false);
    await runAction(async () => {
      if (file.directory) {
        await refreshFiles(file.path);
        return;
      }
      const content = await api.readFile(file.path);
      dispatch({
        type: "set_file",
        path: content.path,
        content: content.content,
        hash: content.hash,
      });
      dispatch({ type: "set_inspector_tab", tab: "changes" });
    });
  }

  async function previewDiff() {
    if (!state.currentFile) return;
    await runAction(async () => {
      const result = await api.previewMutation({
        path: state.currentFile,
        mutation: { kind: "write", content: fileDraft },
        expected_hash: state.fileHash || undefined,
        context_lines: 3,
      });
      dispatch({ type: "set_diff", diffText: result.diff });
      dispatch({ type: "set_inspector_tab", tab: "changes" });
    });
  }

  async function saveFile() {
    if (!state.currentFile) return;
    await runAction(async () => {
      const result = await api.applyMutation({
        path: state.currentFile,
        mutation: { kind: "write", content: fileDraft },
        expected_hash: state.fileHash || undefined,
        context_lines: 3,
      });
      dispatch({ type: "set_diff", diffText: result.preview.diff });
      const content = await api.readFile(state.currentFile);
      dispatch({
        type: "set_file",
        path: content.path,
        content: content.content,
        hash: content.hash,
      });
      await refreshSnapshot();
    });
  }

  async function saveSettings() {
    await savePermissionMode(permissionDraft);
  }

  async function savePermissionMode(mode: PermissionMode) {
    setPermissionDraft(mode);
    await runAction(async () => {
      const app = await api.updateSettings(mode);
      dispatch({ type: "set_app", app });
    });
  }

  async function saveAuthorizationLevel(level: AuthorizationLevel) {
    setAuthorizationDraft(level);
    await runAction(async () => {
      const app = await api.updateSettings(undefined, level);
      dispatch({ type: "set_app", app });
    });
  }

  async function openSettingsPage() {
    setSettingsPageOpen(true);
    if (!modelSettings || modelSettings.scope !== modelSettingsScope) {
      await loadModelSettings(modelSettingsScope);
    }
  }

  function closeSettingsDialog() {
    setSettingsPageOpen(false);
    setModelSettingsResult("");
    setModelSettingsTestResult(undefined);
  }

  async function loadModelSettings(scope: ModelSettingsScope) {
    await runAction(async () => {
      setModelSettings(await api.getProviderSettings(scope));
      setModelSettingsScope(scope);
      setModelSettingsResult("");
      setModelSettingsTestResult(undefined);
    });
  }

  async function saveModelSettings(input: ProviderSettingsInput) {
    await runAction(async () => {
      const app = await api.saveProviderSettings(input);
      dispatch({ type: "set_app", app });
      setModelDraft(app.model);
      setModelSettings(await api.getProviderSettings(input.scope));
      setModelSettingsResult(t("saveState"));
      setModelSettingsTestResult(undefined);
    });
  }

  async function testModelSettings(input: ProviderSettingsInput) {
    await runAction(async () => {
      const result = await api.testProviderSettings(input);
      setModelSettingsResult(result.message);
      setModelSettingsTestResult(result);
    });
  }

  async function sendMessage(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const message = composerValue.trim();
    if (
      (!message && pendingAttachments.length === 0) ||
      submittingMessage ||
      sessionHasActiveRun
    ) {
      return;
    }
    chatStickToBottomRef.current = true;
    setComposerValue("");
    setStreamingText("");
    setRunActive(false);
    dispatch({ type: "clear_error" });
    setSubmittingMessage(true);
    try {
      await activateProjectIfNeeded(selectedProjectPath);
      if (draftTask || !stateRef.current.app?.current_session_id) {
        await api.newSession();
      }
      const attachments = pendingAttachments.map((attachment) => ({
        path: attachment.path,
      }));
      if (attachments.length > 0) {
        await api.sendMessage(message, attachments);
      } else {
        await api.sendMessage(message);
      }
      setPendingAttachments([]);
      // Drop draftTask immediately so that permission dialogs emitted by the
      // agent (which starts running on the backend as soon as sendMessage returns)
      // are visible without waiting for the trailing getAppState/listSessions round-trips.
      setDraftTask(false);
      const [app, sessions] = await Promise.all([
        api.getAppState(),
        api.listSessions(),
      ]);
      dispatch({ type: "set_app", app });
      dispatch({ type: "set_sessions", sessions });
      rememberProject(app.project_path, sessions, true);
      setModelDraft(app.model);
      setPermissionDraft(app.permission_mode);
    } catch (error) {
      if (isActiveRunError(error)) {
        setComposerValue(message);
        await refreshSnapshot();
        await refreshRuntimeState();
        return;
      }
      dispatch({ type: "set_error", error });
      await explainError(error);
    } finally {
      setSubmittingMessage(false);
    }
  }

  async function chooseAttachments() {
    const dialogModule = await import("@tauri-apps/plugin-dialog");
    const selected = await dialogModule.open({
      multiple: true,
      directory: false,
    });
    const paths = Array.isArray(selected)
      ? selected
      : typeof selected === "string"
        ? [selected]
        : [];
    addPendingAttachments(paths.map((path) => attachmentFromPath(path)));
  }

  function addPendingAttachments(attachments: PendingAttachment[]) {
    setPendingAttachments((current) => {
      const next = [...current];
      for (const attachment of attachments) {
        if (
          !attachment.path ||
          next.some((item) => item.path === attachment.path)
        ) {
          continue;
        }
        next.push(attachment);
      }
      return next.slice(0, 10);
    });
  }

  function removePendingAttachment(path: string) {
    setPendingAttachments((current) =>
      current.filter((attachment) => attachment.path !== path),
    );
  }

  function handleDroppedAttachments(files: FileList) {
    addPendingAttachments(
      Array.from(files).map((file) => {
        const path = (file as File & { path?: string }).path ?? file.name;
        return {
          path,
          name: file.name,
          size: file.size,
          mime_type: file.type || undefined,
        };
      }),
    );
  }

  async function sendAgentAction(message: string) {
    if (submittingMessage || sessionHasActiveRun) return;
    chatStickToBottomRef.current = true;
    dispatch({ type: "clear_error" });
    setSubmittingMessage(true);
    try {
      await activateProjectIfNeeded(selectedProjectPath);
      if (draftTask || !stateRef.current.app?.current_session_id) {
        await api.newSession();
      }
      await api.sendMessage(message);
      // Drop draftTask immediately so permission dialogs are visible right away.
      setDraftTask(false);
      const [app, snapshot, sessions] = await Promise.all([
        api.getAppState(),
        api.getSessionSnapshot(),
        api.listSessions(),
      ]);
      dispatch({ type: "set_app", app });
      dispatch({ type: "set_snapshot", snapshot });
      dispatch({ type: "set_sessions", sessions });
      rememberProject(app.project_path, sessions, true);
      setModelDraft(app.model);
      setPermissionDraft(app.permission_mode);
    } catch (error) {
      if (isActiveRunError(error)) {
        await refreshSnapshot();
        await refreshRuntimeState();
        return;
      }
      dispatch({ type: "set_error", error });
      await explainError(error);
    } finally {
      setSubmittingMessage(false);
    }
  }

  async function stopGeneration() {
    const currentRunView = deriveAgentRunView(stateRef.current);
    const shouldMarkCancelled =
      Boolean(stateRef.current.app?.active_run) ||
      ["running", "planning", "blocked"].includes(currentRunView.status);
    // Optimistically clear local streaming state so the UI responds instantly.
    setStreamingText("");
    setRunActive(false);
    dispatch({ type: "clear_permission" });
    if (shouldMarkCancelled) {
      dispatch({
        type: "runtime_event",
        event: {
          type: "cancelled",
          timestamp: new Date().toISOString(),
          payload: { message: t("runtimeCancelled") },
        },
      });
    }
    // Fire-and-forget: the backend cancellation is non-blocking so the user
    // sees immediate feedback. If the IPC call hangs, the optimistic UI state
    // is already correct.
    api.stopGeneration().catch(() => {});
    // Refresh in the background — don't block the caller.
    refreshRuntimeState().catch(() => {});
  }

  async function respondPermission(
    allow: boolean,
    alwaysAllowSession: boolean,
  ) {
    const payload = state.pendingPermission?.payload as
      | { id?: string }
      | undefined;
    if (!payload?.id) return;
    // Use a direct call — runAction is inappropriate here because:
    // 1. It dispatches set_busy/clear_error which interfere with the dialog state.
    // 2. The IPC call is sub-millisecond; busy state is meaningless noise.
    // 3. On failure, the dialog stays open and we show the error without wiping
    //    existing run context.
    try {
      await api.respondPermission(payload.id!, allow, alwaysAllowSession);
      dispatch({ type: "clear_permission" });
    } catch (error) {
      dispatch({ type: "set_error", error });
    }
  }

  async function createPlan(goal: string) {
    const trimmed = goal.trim();
    if (!trimmed) return;
    await runAction(async () => {
      await api.createTaskPlan(trimmed);
      await refreshSnapshot();
    });
  }

  async function restoreCheckpoint(id: string) {
    await runAction(async () => {
      await api.revertCheckpoint(id);
      await refreshSnapshot();
    });
  }

  async function refreshGitStatus() {
    try {
      const status = await api.gitStatus();
      dispatch({ type: "set_git_status", gitStatus: status });
    } catch {
      dispatch({
        type: "set_git_status",
        gitStatus: {
          branch: "",
          ahead: 0,
          behind: 0,
          staged: [],
          unstaged: [],
          untracked: [],
          is_repo: false,
        },
      });
    }
  }

  async function gitAdd(path: string) {
    await runAction(async () => {
      await api.gitAdd(path);
      await refreshGitStatus();
    });
  }

  async function gitUnstage(path: string) {
    await runAction(async () => {
      await api.gitRestore(path, true);
      await refreshGitStatus();
    });
  }

  async function gitRestore(path: string, staged: boolean) {
    await runAction(async () => {
      await api.gitRestore(path, staged);
      await refreshGitStatus();
    });
  }

  async function gitCommit(message: string) {
    await runAction(async () => {
      await api.gitCommit(message);
      await refreshGitStatus();
    });
  }

  async function gitDiff(path: string, staged: boolean) {
    return api.gitDiff(path, staged);
  }

  function switchTheme() {
    const theme = state.theme === "light" ? "dark" : "light";
    persistTheme(theme);
    dispatch({ type: "set_theme", theme });
  }

  function switchLocale() {
    const nextLocale = locale === "zh-CN" ? "en-US" : "zh-CN";
    persistLocale(nextLocale);
    setLocale(nextLocale);
  }

  async function switchActiveModel(provider: string, model: string) {
    await runAction(async () => {
      const app = await api.setActiveModel(provider, model);
      dispatch({ type: "set_app", app });
      setModelDraft(app.model);
      setModelSettings(await api.getProviderSettings("global"));
    });
  }

  async function addProject(path: string) {
    const trimmed = path.trim();
    if (!trimmed || state.busy) return;
    await runAction(async () => {
      const sessions = await api.listProjectSessions(trimmed);
      const projectPath = sessions[0]?.project_path ?? trimmed;
      rememberProject(projectPath, sessions, true);
      setDraftTask(false);
      setProjectSwitcherOpen(false);
    });
  }

  const toggleSidebarProject = useCallback((path: string) => {
    setSidebarExpanded((prev) => ({ ...prev, [path]: !(prev[path] ?? true) }));
  }, []);

  const sidebarElRef = useRef<HTMLElement | null>(null);
  const handleSidebarDragStart = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      const startWidth = sidebarWidth;
      sidebarDragRef.current = { startX: e.clientX, startWidth };
      document.body.style.userSelect = "none";
      document.body.style.cursor = "col-resize";
      const sidebarEl = (e.currentTarget as HTMLElement).closest<HTMLElement>(
        ".app-sidebar",
      );
      if (sidebarEl) sidebarElRef.current = sidebarEl;
      const handleMove = (moveEvent: MouseEvent) => {
        if (!sidebarDragRef.current) return;
        const delta = moveEvent.clientX - sidebarDragRef.current.startX;
        const nextWidth = Math.max(
          200,
          Math.min(420, sidebarDragRef.current.startWidth + delta),
        );
        if (sidebarElRef.current)
          sidebarElRef.current.style.width = `${nextWidth}px`;
        sidebarDragRef.current._nextWidth = nextWidth;
      };
      const handleUp = () => {
        const nextWidth = sidebarDragRef.current?._nextWidth;
        sidebarDragRef.current = null;
        sidebarElRef.current = null;
        document.body.style.userSelect = "";
        document.body.style.cursor = "";
        document.removeEventListener("mousemove", handleMove);
        document.removeEventListener("mouseup", handleUp);
        if (nextWidth != null) setSidebarWidth(nextWidth);
      };
      document.addEventListener("mousemove", handleMove);
      document.addEventListener("mouseup", handleUp);
    },
    [sidebarWidth],
  );

  async function openFolderPicker() {
    if (state.busy) return;
    try {
      const dialogModule = await import("@tauri-apps/plugin-dialog");
      const selected = await dialogModule.open({
        directory: true,
        multiple: false,
        title: t("openProject"),
      });
      if (selected && typeof selected === "string") {
        await addProject(selected);
      }
    } catch {
      setProjectSwitcherOpen(true);
    }
  }

  async function newSessionForProject(projectPath: string) {
    if (state.busy) return;
    setSettingsPageOpen(false);
    setDraftTask(true);
    setComposerValue("");
    setSelectedProjectPath(projectPath);
    dispatch({ type: "set_inspector_tab", tab: "plan" });
    setTimeout(() => composerRef.current?.focus(), 0);
  }

  function setInspectorTab(tab: InspectorTab) {
    setSettingsPageOpen(false);
    dispatch({ type: "set_inspector_tab", tab });
  }

  const changeItems = timelineItems.filter((item) => item.kind === "file");
  const activeProjectSessions =
    projectSessionsByPath[activeProjectPath]?.length ?? state.sessions.length;
  const showChat = state.activeInspectorTab === "plan";

  return {
    state,
    composerValue,
    setComposerValue,
    modelDraft,
    setModelDraft,
    permissionDraft,
    setPermissionDraft,
    authorizationDraft,
    saveAuthorizationLevel,
    locale,
    draftTask,
    projectSwitcherOpen,
    closeProjectSwitcher: () => setProjectSwitcherOpen(false),
    settingsPageOpen,
    modelSettings,
    modelSettingsScope,
    modelSettingsResult,
    modelSettingsTestResult,
    projectRegistry,
    selectedProjectPath,
    setSelectedProjectPath,
    projectSessionsByPath,
    sidebarExpanded,
    streamingText,
    sidebarWidth,
    composerRef,
    chatScrollRef,
    handleChatScroll,
    visibleMessages,
    visibleRunView,
    visiblePlan,
    visibleTimelineItems,
    visiblePendingPermission,
    activeProjectPath,
    fileReview,
    timelineItems,
    changeItems,
    activeProjectSessions,
    showChat,
    interactionBusy,
    hasActiveRun: sessionHasActiveRun,
    setFileDraft,
    toggleSidebarProject,
    newSessionForProject,
    resumeSession,
    deleteSession,
    removeProject,
    openFolderPicker,
    handleSidebarDragStart,
    openFile,
    previewDiff,
    saveFile,
    saveSettings,
    savePermissionMode,
    openSettingsPage,
    closeSettingsDialog,
    loadModelSettings,
    saveModelSettings,
    testModelSettings,
    sendMessage,
    sendAgentAction,
    chooseAttachments,
    pendingAttachments,
    removePendingAttachment,
    handleDroppedAttachments,
    stopGeneration,
    respondPermission,
    createPlan,
    restoreCheckpoint,
    refreshGitStatus,
    gitAdd,
    gitUnstage,
    gitRestore,
    gitCommit,
    gitDiff,
    switchTheme,
    switchLocale,
    switchActiveModel,
    addProject,
    setInspectorTab,
  };
}

function attachmentFromPath(path: string): PendingAttachment {
  const normalized = path.replaceAll("\\", "/");
  const name = normalized.split("/").filter(Boolean).at(-1) ?? path;
  return { path, name };
}

async function syncNativeWindowTheme(theme: ThemeMode) {
  try {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().setTheme(theme);
  } catch {
    // Browser tests and unsupported shells do not expose Tauri window APIs.
  }
}

function isNearScrollBottom(el: HTMLElement, threshold = 160) {
  return el.scrollHeight - el.scrollTop - el.clientHeight < threshold;
}
