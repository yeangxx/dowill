import {
  useCallback,
  useEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
} from "react";
import {
  Bot,
  Check,
  CircleStop,
  Code2,
  PanelRight,
  FileText,
  Hammer,
  RefreshCw,
  Send,
  TestTube2,
  Wrench,
} from "lucide-react";
import ReactMarkdown from "react-markdown";
import remarkBreaks from "remark-breaks";
import remarkGfm from "remark-gfm";
import { api as defaultApi, type ApiClient } from "./ipc";
import { getInitialLocale, persistLocale, setDocumentLocale, t } from "./i18n";
import { createInitialState, persistTheme, workbenchReducer } from "./store";
import {
  deriveAgentRunView,
  derivePermissionReview,
  deriveRunTimeline,
} from "./runView";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type {
  Checkpoint,
  DesktopAppState,
  ErrorDiagnostic,
  FileEntry,
  FileReviewState,
  InspectorTab,
  LogEntry,
  RunTimelineItem,
  PermissionMode,
  LocaleMode,
  RuntimeEvent,
  SessionMessage,
  SessionSummary,
  TaskPlan,
} from "./types";
import { CodexSidebar } from "./components/sidebar/CodexSidebar";
import { ProjectSwitcher } from "./components/sidebar/ProjectSwitcher";
import { TaskTopbar } from "./components/topbar/TaskTopbar";
import { Panel, List } from "./components/common/Panel";
import { loadProjectRegistry, persistProjectRegistry, type ProjectRegistryEntry } from "./projectRegistry";
import { defaultListenRuntimeEvent, type ListenRuntimeEvent } from "./runtimeEvents";
import { findSessionById, parentDirectory } from "./utils";

interface AppProps {
  api?: ApiClient;
  listenRuntimeEvent?: ListenRuntimeEvent;
}


function cockpitTabs(): { label: string; tab: InspectorTab }[] {
  return [
    { label: t("overview"), tab: "plan" },
    { label: t("files"), tab: "files" },
    { label: t("changes"), tab: "changes" },
    { label: t("terminal"), tab: "terminal" },
    { label: t("logs"), tab: "logs" },
    { label: t("reports"), tab: "diagnostics" },
  ];
}

export function App({
  api = defaultApi,
  listenRuntimeEvent = defaultListenRuntimeEvent,
}: AppProps) {
  const [state, dispatch] = useReducer(workbenchReducer, undefined, () =>
    createInitialState(),
  );
  const [composerValue, setComposerValue] = useState("");
  const [fileDraft, setFileDraft] = useState("");
  const [modelDraft, setModelDraft] = useState("");
  const [permissionDraft, setPermissionDraft] = useState<PermissionMode>("ask");
  const [locale, setLocale] = useState<LocaleMode>(() => getInitialLocale());
  const [draftTask, setDraftTask] = useState(false);
  const [projectSwitcherOpen, setProjectSwitcherOpen] = useState(false);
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
  const [sidebarWidth, setSidebarWidth] = useState(260);
  const sidebarDragRef = useRef<{
    startX: number;
    startWidth: number;
    _nextWidth?: number;
  } | null>(null);
  const stateRef = useRef(state);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const chatScrollRef = useRef<HTMLDivElement>(null);
  const runView = useMemo(() => deriveAgentRunView(state), [state, locale]);
  const sessionHasActiveRun =
    state.app?.active_run ??
    ["running", "planning", "blocked"].includes(runView.status);
  const interactionBusy = state.busy || submittingMessage || sessionHasActiveRun;
  const timelineItems = useMemo(
    () => deriveRunTimeline(state.timeline),
    [state.timeline, locale],
  );
  const emptyRunView = useMemo(
    () => deriveAgentRunView({ messages: [], timeline: [] }),
    [locale],
  );
  const visibleMessages = useMemo(
    () => (draftTask ? [] : state.messages.filter(isConversationMessage)),
    [draftTask, state.messages],
  );
  const visibleRunView = draftTask ? emptyRunView : runView;
  const visiblePlan = draftTask ? undefined : state.plan;
  const visibleTimelineItems = draftTask ? [] : timelineItems;
  const visiblePendingPermission = draftTask
    ? undefined
    : state.pendingPermission;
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
  useEffect(() => {
    setDocumentLocale(locale);
  }, [locale]);
  useEffect(() => {
    document.documentElement.dataset.theme = state.theme;
  }, [state.theme]);
  useEffect(() => {
    persistProjectRegistry(projectRegistry);
  }, [projectRegistry]);

  useEffect(() => {
    let unlisten: UnlistenFn | undefined;
    let disposed = false;
    void runAction(async () => {
      const [app, sessions, files, snapshot, logs, modelDiagnostics] =
        await Promise.all([
          api.getAppState(),
          api.listSessions(),
          api.listFiles("."),
          api.getSessionSnapshot(),
          api.listLogs(),
          api.getModelDiagnostics(),
        ]);
      dispatch({
        type: "bootstrap",
        app,
        sessions,
        files,
        snapshot,
        logs,
        modelDiagnostics,
      });
      rememberProject(app.project_path, sessions, true);
      await refreshKnownProjectSessions(app.project_path, sessions, projectRegistry);
      setModelDraft(app.model);
      setPermissionDraft(app.permission_mode);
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

  useEffect(() => {
    if (chatScrollRef.current) {
      chatScrollRef.current.scrollTop = chatScrollRef.current.scrollHeight;
    }
  }, [state.messages, state.timeline, streamingText]);

  async function handleRuntimeEvent(event: RuntimeEvent) {
    dispatch({ type: "runtime_event", event });
    if (event.type === "run_started") {
      setSubmittingMessage(false);
      await refreshRuntimeState();
    }
    if (event.type === "permission_request") {
      setSubmittingMessage(false);
    }
    if (event.type === "text_delta") {
      const payload = event.payload as { text?: string };
      if (payload.text) {
        setStreamingText((prev) => prev + payload.text);
      }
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
      setStreamingText("");
      await refreshSnapshot();
    }
    if (event.type === "file_change") {
      await refreshFiles(stateRef.current.currentDirectory);
    }
    if (["error", "interrupted", "cancelled", "done"].includes(event.type)) {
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

  async function refreshAll() {
    await runAction(async () => {
      const [app, sessions, files, snapshot, logs, modelDiagnostics] =
        await Promise.all([
          api.getAppState(),
          api.listSessions(),
          api.listFiles(state.currentDirectory),
          api.getSessionSnapshot(),
          api.listLogs(),
          api.getModelDiagnostics(),
        ]);
      dispatch({
        type: "bootstrap",
        app,
        sessions,
        files,
        snapshot,
        logs,
        modelDiagnostics,
      });
      setModelDraft(app.model);
      setPermissionDraft(app.permission_mode);
      rememberProject(app.project_path, sessions, true);
      await refreshKnownProjectSessions(app.project_path, sessions);
    });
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
    dispatch({ type: "set_app", app });
    dispatch({ type: "set_snapshot", snapshot });
  }

  async function refreshFiles(path = state.currentDirectory) {
    dispatch({
      type: "set_files",
      files: await api.listFiles(path),
      currentDirectory: path,
    });
  }

  async function refreshProjectWorkspace(directory = ".") {
    const [app, sessions, files, snapshot, logs, modelDiagnostics] =
      await Promise.all([
        api.getAppState(),
        api.listSessions(),
        api.listFiles(directory),
        api.getSessionSnapshot(),
        api.listLogs(),
        api.getModelDiagnostics(),
      ]);
    dispatch({
      type: "bootstrap",
      app,
      sessions,
      files,
      snapshot,
      logs,
      modelDiagnostics,
    });
    rememberProject(app.project_path, sessions, true);
    await refreshKnownProjectSessions(app.project_path, sessions);
    setModelDraft(app.model);
    setPermissionDraft(app.permission_mode);
  }

  function rememberProject(
    path: string,
    sessions?: SessionSummary[],
    select = false,
  ) {
    if (!path) return;
    const entry = { path, updatedAt: new Date().toISOString() };
    setProjectRegistry((current) =>
      [entry, ...current.filter((item) => item.path !== path)].slice(0, 12),
    );
    if (sessions) {
      setProjectSessionsByPath((current) => ({ ...current, [path]: sessions }));
    }
    if (select) {
      setSelectedProjectPath(path);
    }
  }

  async function refreshKnownProjectSessions(
    activePath: string,
    activeSessions: SessionSummary[],
    knownProjects = projectRegistry,
  ) {
    const paths = Array.from(
      new Set([
        ...knownProjects.map((project) => project.path),
        activePath,
      ].filter(Boolean)),
    );
    const entries = await Promise.all(
      paths.map(async (path) => {
        if (path === activePath) {
          return [path, activeSessions] as const;
        }
        try {
          return [path, await api.listProjectSessions(path)] as const;
        } catch {
          return undefined;
        }
      }),
    );
    setProjectSessionsByPath((current) => {
      const next = { ...current };
      for (const entry of entries) {
        if (entry) {
          next[entry[0]] = entry[1];
        }
      }
      return next;
    });
  }

  async function activateProjectIfNeeded(projectPath?: string) {
    const targetPath =
      projectPath || selectedProjectPath || stateRef.current.app?.project_path;
    if (!targetPath || targetPath === stateRef.current.app?.project_path)
      return false;
    await api.openProject(targetPath);
    dispatch({ type: "clear_review_state" });
    return true;
  }

  async function newSession() {
    if (state.busy) return;
    setDraftTask(true);
    setComposerValue("");
    dispatch({ type: "set_inspector_tab", tab: "plan" });
    setTimeout(() => composerRef.current?.focus(), 0);
  }

  async function resumeSession(id: string) {
    if (state.busy) return;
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

  async function openFile(file: FileEntry) {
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
      const result = await api.previewDiff(state.currentFile, fileDraft);
      dispatch({ type: "set_diff", diffText: result.diff });
      dispatch({ type: "set_inspector_tab", tab: "changes" });
    });
  }

  async function saveFile() {
    if (!state.currentFile) return;
    await runAction(async () => {
      await api.saveFile(
        state.currentFile,
        fileDraft,
        state.fileHash || undefined,
      );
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
    await runAction(async () => {
      const app = await api.updateSettings(modelDraft, permissionDraft);
      dispatch({ type: "set_app", app });
      dispatch({
        type: "set_model_diagnostics",
        modelDiagnostics: await api.getModelDiagnostics(),
      });
    });
  }

  async function sendMessage(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const message = composerValue.trim();
    if (!message || submittingMessage || sessionHasActiveRun) return;
    setComposerValue("");
    setStreamingText("");
    dispatch({ type: "clear_error" });
    setSubmittingMessage(true);
    try {
      await activateProjectIfNeeded(selectedProjectPath);
      if (draftTask || !stateRef.current.app?.current_session_id) {
        await api.newSession();
      }
      await api.sendMessage(message);
      const [app, sessions] = await Promise.all([
        api.getAppState(),
        api.listSessions(),
      ]);
      dispatch({ type: "set_app", app });
      dispatch({ type: "set_sessions", sessions });
      rememberProject(app.project_path, sessions, true);
      setModelDraft(app.model);
      setPermissionDraft(app.permission_mode);
      setDraftTask(false);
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

async function sendAgentAction(message: string) {
    if (submittingMessage || sessionHasActiveRun) return;
    dispatch({ type: "clear_error" });
    setSubmittingMessage(true);
    try {
      if (draftTask || !stateRef.current.app?.current_session_id) {
        await api.newSession();
      }
      await api.sendMessage(message);
      await refreshSnapshot();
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
    setStreamingText("");
    await api.stopGeneration();
    await refreshSnapshot();
  }

  async function respondPermission(
    allow: boolean,
    alwaysAllowSession: boolean,
  ) {
    const payload = state.pendingPermission?.payload as
      | { id?: string }
      | undefined;
    if (!payload?.id) return;
    await runAction(async () => {
      await api.respondPermission(payload.id!, allow, alwaysAllowSession);
      dispatch({ type: "clear_permission" });
    });
  }

  async function createPlan(goal: string) {
    const trimmed = goal.trim();
    if (!trimmed) return;
    await runAction(async () => {
      await api.createTaskPlan(trimmed);
      await refreshSnapshot();
    });
  }

  async function clearPlan() {
    await runAction(async () => {
      await api.clearTaskPlan();
      await refreshSnapshot();
    });
  }

  async function restoreCheckpoint(id: string) {
    await runAction(async () => {
      await api.revertCheckpoint(id);
      await refreshSnapshot();
    });
  }

  async function openLog(path: string) {
    await runAction(async () => {
      const log = await api.readLogFile(path, 240);
      dispatch({
        type: "set_log_content",
        path: log.path,
        content: log.content,
      });
      dispatch({ type: "set_inspector_tab", tab: "logs" });
    });
  }

  async function refreshDiagnostics() {
    await runAction(async () => {
      dispatch({
        type: "set_model_diagnostics",
        modelDiagnostics: await api.getModelDiagnostics(),
      });
    });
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

  function toggleSidebarProject(path: string) {
    setSidebarExpanded((prev) => ({ ...prev, [path]: !prev[path] }));
  }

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
        // Direct DOM manipulation — avoids React re-render on every pixel
        if (sidebarElRef.current)
          sidebarElRef.current.style.width = `${nextWidth}px`;
        // Store for commit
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
        // Commit final width to React state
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
      // Fallback: open the project switcher dialog
      setProjectSwitcherOpen(true);
    }
  }

  async function newSessionForProject(projectPath: string) {
    if (state.busy) return;
    setDraftTask(true);
    setComposerValue("");
    setSelectedProjectPath(projectPath);
    dispatch({ type: "set_inspector_tab", tab: "plan" });
    setTimeout(() => composerRef.current?.focus(), 0);
  }

  const changeItems = timelineItems.filter((item) => item.kind === "file");
  const activeProjectSessions =
    projectSessionsByPath[activeProjectPath]?.length ?? state.sessions.length;
  const showChat = state.activeInspectorTab === "plan";

  const workspaceContent = showChat ? null : state.activeInspectorTab ===
    "files" ? (
    <FilesPanel
      currentDirectory={state.currentDirectory}
      currentFile={state.currentFile}
      files={state.files}
      onOpen={openFile}
    />
  ) : state.activeInspectorTab === "changes" ? (
    <ChangesPanel
      currentFile={state.currentFile}
      review={fileReview}
      fileItems={changeItems}
      checkpoints={state.checkpoints}
      onFileDraft={setFileDraft}
      onPreviewDiff={previewDiff}
      onSaveFile={saveFile}
      onRestoreCheckpoint={restoreCheckpoint}
    />
  ) : state.activeInspectorTab === "terminal" ? (
    <TerminalPanel items={timelineItems} />
  ) : state.activeInspectorTab === "logs" ? (
    <LogsPanel
      logs={state.logs}
      selectedPath={state.selectedLogPath}
      content={state.logContent}
      onOpen={openLog}
    />
  ) : state.activeInspectorTab === "settings" ? (
    <SettingsPanel
      app={state.app}
      modelDraft={modelDraft}
      permissionDraft={permissionDraft}
      onModelDraft={setModelDraft}
      onPermissionDraft={setPermissionDraft}
      onSave={saveSettings}
    />
  ) : state.activeInspectorTab === "diagnostics" ? (
    <DiagnosticsPanel
      report={state.modelDiagnostics}
      onRefresh={refreshDiagnostics}
      onTest={() =>
        api.testModelProfile(state.modelDiagnostics?.active_profile)
      }
      onCalibrate={async () => {
        await runAction(async () => {
          dispatch({
            type: "set_model_diagnostics",
            modelDiagnostics: await api.applyModelCalibration(),
          });
        });
      }}
    />
  ) : null;

  return (
    <main className="cockpit-shell">
      {/* ====== LEFT SIDEBAR: Project Tree ====== */}
      <CodexSidebar
        app={state.app}
        projects={projectRegistry}
        sessionsByPath={projectSessionsByPath}
        activeProjectPath={selectedProjectPath || activeProjectPath}
        activeSessionId={state.app?.current_session_id}
        sidebarExpanded={sidebarExpanded}
        sidebarWidth={sidebarWidth}
        onToggleProject={toggleSidebarProject}
        onNewSessionForProject={newSessionForProject}
        onResume={resumeSession}
        onOpenFolderPicker={openFolderPicker}
        onSettings={() =>
          dispatch({ type: "set_inspector_tab", tab: "settings" })
        }
        onResizeStart={handleSidebarDragStart}
        busy={state.busy}
        draftTask={draftTask}
      />

      {/* ====== CENTER: Chat or other tab content ====== */}
      <section className="cockpit-main" aria-label="Task workspace">
        <TaskTopbar
          app={state.app}
          runView={visibleRunView}
          modelDraft={modelDraft}
          permissionDraft={permissionDraft}
          onModelDraft={setModelDraft}
          onPermissionDraft={setPermissionDraft}
          onSave={saveSettings}
          onStop={() => void stopGeneration()}
          onTheme={switchTheme}
          onLocale={switchLocale}
          busy={state.busy}
          theme={state.theme}
          locale={locale}
        />
        <nav className="cockpit-tabs" aria-label="Task views">
          {cockpitTabs().map((tab) => (
            <button
              key={tab.tab}
              type="button"
              className={
                state.activeInspectorTab === tab.tab
                  ? "cockpit-tab active"
                  : "cockpit-tab"
              }
              onClick={() =>
                dispatch({ type: "set_inspector_tab", tab: tab.tab })
              }
            >
              {tab.label}
            </button>
          ))}
        </nav>
        <section className="cockpit-content">
          {showChat ? (
            <OverviewView
              messages={visibleMessages}
              runView={visibleRunView}
              plan={visiblePlan}
              verification={visibleRunView.verification}
              timelineItems={visibleTimelineItems}
              composerValue={composerValue}
              busy={interactionBusy}
              error={state.error}
              errorDiagnostic={state.errorDiagnostic}
              onComposerChange={setComposerValue}
              onSubmit={sendMessage}
              onCreatePlan={createPlan}
              composerRef={composerRef}
              draftTask={draftTask}
              chatScrollRef={chatScrollRef}
              streamingText={streamingText}
            />
          ) : (
            <div style={{ padding: 12 }}>{workspaceContent}</div>
          )}
        </section>
        <PermissionDialog
          event={visiblePendingPermission}
          onRespond={respondPermission}
        />
        <ProjectSwitcher
          open={projectSwitcherOpen}
          currentPath={state.app?.project_path}
          projects={projectRegistry}
          sessionsByPath={projectSessionsByPath}
          selectedProjectPath={selectedProjectPath}
          busy={state.busy}
          onClose={() => setProjectSwitcherOpen(false)}
          onOpen={addProject}
          onSelectProject={setSelectedProjectPath}
        />
      </section>

      <AgentSidebar
        app={state.app}
        runView={visibleRunView}
        sessionCount={activeProjectSessions}
        busy={interactionBusy}
        onAction={sendAgentAction}
        onSettings={() =>
          dispatch({ type: "set_inspector_tab", tab: "settings" })
        }
      />
    </main>
  );
}

/* ================================================================
   CODEX-STYLE LEFT SIDEBAR — project tree with nested conversations
   ================================================================ */
/* ================================================================
   CODEX-STYLE CHAT VIEW — center panel
   ================================================================ */
function OverviewView({
  messages,
  runView,
  plan,
  verification,
  timelineItems,
  composerValue,
  busy,
  error,
  errorDiagnostic,
  onComposerChange,
  onSubmit,
  onCreatePlan,
  composerRef,
  draftTask,
  chatScrollRef,
  streamingText,
}: {
  messages: SessionMessage[];
  runView: ReturnType<typeof deriveAgentRunView>;
  plan?: TaskPlan;
  verification: ReturnType<typeof deriveAgentRunView>["verification"];
  timelineItems: RunTimelineItem[];
  composerValue: string;
  busy: boolean;
  error: string;
  errorDiagnostic: unknown;
  onComposerChange: (value: string) => void;
  onSubmit: (event: React.FormEvent<HTMLFormElement>) => void;
  onCreatePlan: (goal: string) => Promise<void>;
  composerRef: React.RefObject<HTMLTextAreaElement | null>;
  draftTask: boolean;
  chatScrollRef: React.RefObject<HTMLDivElement | null>;
  streamingText: string;
}) {
  const [goal, setGoal] = useState("");
  const steps = plan?.steps ?? [];
  const activity = agentActivityCopy(runView.status);
  const overviewDetail = runOverviewDetail(runView.status, plan);
  const recentTimeline = timelineItems
    .filter((item) => item.kind !== "tool" && item.kind !== "verification")
    .slice(-6)
    .reverse();
  const changedFiles = timelineItems
    .filter((item) => item.kind === "file")
    .slice(-6)
    .reverse();

  async function submitPlan(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = goal.trim();
    if (!trimmed) return;
    await onCreatePlan(trimmed);
    setGoal("");
  }

  function handleKeyDown(event: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (
      (event.ctrlKey || event.metaKey) &&
      event.key === "Enter" &&
      composerValue.trim().length > 0 &&
      !busy
    ) {
      event.preventDefault();
      event.currentTarget.form?.requestSubmit();
    }
  }

  return (
    <div className="codex-chat overview-shell">
      <details className="run-details">
        <summary>
          <span className={`run-status-dot run-status-${runView.status}`} />
          <span className="run-summary-main">
            <strong>{activity.title}</strong>
            <small>{overviewDetail}</small>
          </span>
          <span className="run-summary-meta">
            {steps.length} {t("tasks")} · {changedFiles.length} {t("files")}
          </span>
        </summary>
        <section className="overview-board">
          <Panel title={t("taskProgress")} className="progress-card">
            <TaskProgress
              runView={runView}
              verification={verification}
              plan={plan}
            />
          </Panel>
          <Panel title={t("currentStep")} className="overview-card">
            <div className="current-heading">
              <strong>{runView.phase?.label ?? activity.title}</strong>
              <p>{overviewDetail}</p>
            </div>
            {steps.length > 0 ? (
              <div className="subtask-list">
                {steps.map((step) => (
                  <div key={step.id} className={`subtask-row ${step.status}`}>
                    <span className="subtask-dot" aria-hidden="true" />
                    <span>{step.title}</span>
                    <small>{step.status}</small>
                  </div>
                ))}
              </div>
            ) : (
              <div className="muted">{t("noPlan")}</div>
            )}
            <form className="inline-plan-form" onSubmit={submitPlan}>
              <label className="field">
                <span>{t("planGoal")}</span>
                <input
                  value={goal}
                  onChange={(e) => setGoal(e.target.value)}
                  placeholder={t("planGoal")}
                />
              </label>
              <button
                type="submit"
                className="command"
                disabled={busy || goal.trim().length === 0}
              >
                {t("create")}
              </button>
            </form>
          </Panel>
          <Panel title={t("activityTimeline")} className="overview-card">
            {recentTimeline.length === 0 ? (
              <div className="muted">{t("empty")}</div>
            ) : (
              <div className="activity-list">
                {recentTimeline.map((item) => (
                  <div
                    key={item.id}
                    className={`activity-row ${item.status ?? ""}`}
                  >
                    <span className="activity-pin" aria-hidden="true" />
                    <div>
                      <strong>{item.title}</strong>
                      <small>{item.detail}</small>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </Panel>
          <Panel title={t("filesChanged")} className="overview-card">
            {changedFiles.length === 0 ? (
              <div className="muted">{t("noFilesChanged")}</div>
            ) : (
              <div className="file-change-list">
                {changedFiles.map((item) => (
                  <div key={item.id} className="file-change-row">
                    <FileText size={14} aria-hidden="true" />
                    <span>{item.title}</span>
                    <small>{item.status ?? t("tracked")}</small>
                  </div>
                ))}
              </div>
            )}
          </Panel>
        </section>
      </details>

      <div className="codex-chat-messages" ref={chatScrollRef}>
        {error && (
          <div
            className="thread-error"
            style={{ maxWidth: 800, margin: "0 auto 16px" }}
          >
            <strong>{error}</strong>
            {isErrorDiagnostic(errorDiagnostic) ? (
              <ErrorDiagnosticView diagnostic={errorDiagnostic} />
            ) : null}
          </div>
        )}
        {!error && runView.status === "cancelled" ? (
          <div className="thread-notice" role="status">
            <strong>{t("conversationStoppedTitle")}</strong>
            <span>{runView.summary || t("conversationStoppedDetail")}</span>
          </div>
        ) : null}
        {messages.length === 0 ? (
          <div className="codex-chat-empty">
            <strong>{draftTask ? t("newTask") : t("agentReady")}</strong>
            <span>{t("askOpenD")}</span>
            <span className="muted" style={{ fontSize: 12 }}>
              {activity.title}
            </span>
          </div>
        ) : (
          <div style={{ maxWidth: 800, margin: "0 auto" }}>
            {messages.map((message, index) => (
              <ChatMessage
                key={`${message.timestamp}-${index}`}
                message={message}
              />
            ))}
            {streamingText && (
              <div className="chat-message chat-message-assistant">
                <span className="thread-role">OpenD</span>
                <div className="thread-content">
                  <StreamingText text={streamingText} />
                </div>
              </div>
            )}
          </div>
        )}
      </div>

      <div className="codex-composer">
        <form className="codex-composer-form" onSubmit={onSubmit}>
          <textarea
            ref={composerRef}
            aria-label={t("askOpenD")}
            value={composerValue}
            rows={1}
            placeholder={t("askOpenD")}
            onChange={(event) => onComposerChange(event.target.value)}
            onKeyDown={handleKeyDown}
          />
          <button
            type="submit"
            className="codex-send-btn"
            aria-label={t("send")}
            disabled={busy || composerValue.trim().length === 0}
          >
            <Send size={17} aria-hidden="true" />
            <span className="sr-only">{t("send")}</span>
          </button>
        </form>
      </div>
    </div>
  );
}

function StreamingText({ text }: { text: string }) {
  const lines = text.split("\n");
  return (
    <>
      {lines.map((line, i) => {
        if (line.startsWith("```") && i < lines.length - 1) {
          const endIdx = lines.findIndex(
            (l, j) => j > i && l.startsWith("```"),
          );
          if (endIdx > i) {
            const code = lines.slice(i + 1, endIdx).join("\n");
            return (
              <pre
                key={i}
                className="json"
                style={{
                  margin: "8px 0",
                  whiteSpace: "pre-wrap",
                  fontSize: 13,
                }}
              >
                {code}
              </pre>
            );
          }
        }
        if (line.startsWith("```")) return null;
        return (
          <span key={i}>
            {line}
            {i < lines.length - 1 && "\n"}
          </span>
        );
      })}
      <span className="streaming-cursor" />
    </>
  );
}

function runOverviewDetail(
  status: ReturnType<typeof deriveAgentRunView>["status"],
  plan?: TaskPlan,
) {
  if (plan?.goal) return plan.goal;
  switch (status) {
    case "blocked":
      return t("agentWaitingPermission");
    case "running":
    case "planning":
      return t("agentWorking");
    case "failed":
      return t("agentNeedsAttention");
    case "cancelled":
      return t("agentStopped");
    case "complete":
      return t("agentComplete");
    default:
      return t("noMessages");
  }
}

function ChatMessage({ message }: { message: SessionMessage }) {
  const isUser = message.role === "user";
  const roleLabel = isUser
    ? "You"
    : message.role === "system"
        ? "System"
        : "OpenD";
  const content = normalizeMessageText(message.content);
  return (
    <article
      className={`chat-message ${isUser ? "chat-message-user" : `chat-message-${message.role}`}`}
    >
      <span className="thread-role">{roleLabel}</span>
      <div className="thread-content">
        {isUser ? (
          <MessageContent text={content} />
        ) : (
          <MarkdownMessage text={content} />
        )}
      </div>
    </article>
  );
}

function isConversationMessage(message: SessionMessage) {
  if (message.role === "tool") return false;
  if (message.role === "assistant" && !message.content.trim()) return false;
  return ["user", "assistant", "system"].includes(message.role);
}

function normalizeMessageText(text: string) {
  return text.replaceAll("\\u2022", "\u2022");
}

function MessageContent({ text }: { text: string }) {
  if (!text) return null;
  const parts: React.ReactNode[] = [];
  let remaining = text;
  let key = 0;
  while (remaining.length > 0) {
    const codeStart = remaining.indexOf("```");
    if (codeStart === -1) {
      parts.push(...renderInlineContent(remaining, key));
      break;
    }
    if (codeStart > 0) {
      parts.push(...renderInlineContent(remaining.slice(0, codeStart), key));
      key += 10;
    }
    const afterLang = remaining.indexOf("\n", codeStart + 3);
    const closingFence = remaining.indexOf("```", codeStart + 3);
    if (closingFence === -1 || afterLang === -1 || closingFence < afterLang) {
      parts.push(
        <pre key={key++} className="inline-code">
          {remaining.slice(codeStart + 3)}
        </pre>,
      );
      break;
    }
    const code = remaining.slice(afterLang + 1, closingFence);
    parts.push(
      <pre key={key++} className="inline-code">
        {code}
      </pre>,
    );
    remaining = remaining.slice(closingFence + 3);
    key++;
  }
  return <>{parts}</>;
}

function MarkdownMessage({ text }: { text: string }) {
  if (!text) return null;
  return (
    <div className="markdown-message">
      <ReactMarkdown
        remarkPlugins={[remarkGfm, remarkBreaks]}
        components={{
          a: ({ href, children }) => (
            <a href={href} target="_blank" rel="noreferrer">
              {children}
            </a>
          ),
          pre: ({ children }) => <pre className="inline-code">{children}</pre>,
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}

function renderInlineContent(text: string, baseKey: number): React.ReactNode[] {
  const parts: React.ReactNode[] = [];
  const lines = text.split("\n");
  lines.forEach((line, i) => {
    if (line.startsWith("# ")) {
      parts.push(
        <strong
          key={baseKey + i}
          style={{ fontSize: 15, display: "block", marginTop: 8 }}
        >
          {line.slice(2)}
        </strong>,
      );
    } else if (line.startsWith("## ")) {
      parts.push(
        <strong
          key={baseKey + i}
          style={{ fontSize: 14, display: "block", marginTop: 6 }}
        >
          {line.slice(3)}
        </strong>,
      );
    } else if (line.startsWith("- ") || line.startsWith("* ")) {
      parts.push(
        <span key={baseKey + i} style={{ display: "block", paddingLeft: 8 }}>
          \u2022 {line.slice(2)}
        </span>,
      );
    } else {
      parts.push(<span key={baseKey + i}>{line}</span>);
    }
    if (i < lines.length - 1) parts.push(<br key={`br-${baseKey + i}`} />);
  });
  return parts;
}

function TaskProgress({
  runView,
  verification,
  plan,
}: {
  runView: ReturnType<typeof deriveAgentRunView>;
  verification: ReturnType<typeof deriveAgentRunView>["verification"];
  plan?: TaskPlan;
}) {
  const stages = [
    {
      label: t("planning"),
      state: plan
        ? "done"
        : runView.status === "planning"
          ? "active"
          : "pending",
    },
    { label: t("implementation"), state: implementationStage(runView.status) },
    { label: t("testing"), state: verificationStage(verification?.status) },
    {
      label: t("done"),
      state: runView.status === "complete" ? "done" : "pending",
    },
  ];
  return (
    <div className="progress-rail">
      {stages.map((stage, i) => (
        <div
          key={stage.label}
          className={`progress-step ${stage.state}`}
        >
          <span className="progress-dot" aria-hidden="true">
            {stage.state === "done" ? <Check size={11} /> : null}
          </span>
          <strong>{stage.label}</strong>
          <small>{stage.state === "pending" ? t("pending") : stage.state}</small>
          {i < stages.length - 1 ? <span className="progress-connector" /> : null}
        </div>
      ))}
    </div>
  );
}

function implementationStage(status: string) {
  if (status === "complete") return "done";
  if (["running", "blocked", "failed", "cancelled"].includes(status))
    return "active";
  return "pending";
}

function verificationStage(status?: string) {
  if (status === "passed") return "done";
  if (status === "failed") return "active";
  return "pending";
}

function agentActivityCopy(status: string) {
  switch (status) {
    case "blocked":
      return { title: t("agentWaitingPermission") };
    case "running":
    case "planning":
      return { title: t("agentWorking") };
    case "failed":
      return { title: t("agentNeedsAttention") };
    case "cancelled":
      return { title: t("agentStopped") };
    case "complete":
      return { title: t("agentComplete") };
    default:
      return { title: t("agentReady") };
  }
}

function AgentSidebar({
  app,
  runView,
  sessionCount,
  busy,
  onAction,
  onSettings,
}: {
  app?: DesktopAppState;
  runView: ReturnType<typeof deriveAgentRunView>;
  sessionCount: number;
  busy: boolean;
  onAction: (message: string) => Promise<void>;
  onSettings: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const actions = [
    {
      label: t("runTests"),
      icon: <TestTube2 size={15} aria-hidden="true" />,
      prompt:
        "Run the narrowest relevant verification gates for the current task. Report the exact commands and results.",
    },
    {
      label: t("fixIssues"),
      icon: <Wrench size={15} aria-hidden="true" />,
      prompt:
        "Investigate the current failures or issues, implement the smallest safe fix, and verify it.",
    },
    {
      label: t("refactor"),
      icon: <Hammer size={15} aria-hidden="true" />,
      prompt:
        "Refactor the current implementation conservatively without changing public behavior. Keep the change reviewable.",
    },
    {
      label: t("addTests"),
      icon: <TestTube2 size={15} aria-hidden="true" />,
      prompt:
        "Add focused tests for the current behavior or recent change. Keep the tests aligned with existing patterns.",
    },
    {
      label: t("docs"),
      icon: <FileText size={15} aria-hidden="true" />,
      prompt:
        "Update the relevant documentation for the current user-facing or developer-facing behavior.",
    },
    {
      label: t("optimize"),
      icon: <RefreshCw size={15} aria-hidden="true" />,
      prompt:
        "Look for a small, measurable optimization in the current task area and explain the tradeoffs before changing it.",
    },
  ];
  return (
    <aside
      className={`agent-sidebar ${expanded ? "expanded" : "collapsed"}`}
      aria-label={t("agentPanel")}
    >
      <button
        type="button"
        className="agent-sidebar-toggle"
        aria-label={expanded ? t("close") : undefined}
        aria-expanded={expanded}
        onClick={() => setExpanded((value) => !value)}
      >
        <PanelRight size={17} aria-hidden="true" />
        <span className={`agent-status ${runView.status}`} aria-hidden="true" />
        <span>OpenD</span>
      </button>
      <div
        className="agent-sidebar-content"
        aria-hidden={!expanded}
        inert={!expanded}
      >
        <Panel title={t("agent")}>
          <div className="agent-identity">
            <span className="agent-logo">
              <Bot size={22} aria-hidden="true" />
            </span>
            <div>
              <strong>OpenD-1</strong>
              <span>{app?.model ?? runView.title}</span>
            </div>
            <span className={`agent-status ${runView.status}`} aria-hidden="true" />
          </div>
          <p>{t("agentDescription")}</p>
          <div className="agent-state-grid">
            <span>{t("activeModel")}</span>
            <strong>{app?.model ?? "<none>"}</strong>
            <span>{t("permissionMode")}</span>
            <strong>{app?.permission_mode ?? "<none>"}</strong>
            <span>{t("sessions")}</span>
            <strong>{sessionCount}</strong>
          </div>
          <button
            type="button"
            className="command full-command"
            onClick={onSettings}
          >
            <Code2 size={14} aria-hidden="true" />
            <span>{t("editInstructions")}</span>
          </button>
        </Panel>
        <Panel title={t("actions")}>
          <div className="action-grid">
            {actions.map((action) => (
              <button
                key={action.label}
                type="button"
                className="action-button"
                disabled={busy}
                onClick={() => void onAction(action.prompt)}
              >
                {action.icon}
                <span>{action.label}</span>
              </button>
            ))}
          </div>
        </Panel>
        <Panel title={t("context")}>
          <div className="context-grid">
            <span>{t("repository")}</span>
            <strong>{app?.project_path ?? "<none>"}</strong>
            <span>{t("logs")}</span>
            <strong>{app?.logs_dir ?? "<none>"}</strong>
            <span>{t("version")}</span>
            <strong>{app?.app_version ?? "<none>"}</strong>
          </div>
        </Panel>
      </div>
    </aside>
  );
}

function ErrorDiagnosticView({
  diagnostic,
}: {
  diagnostic: ErrorDiagnostic;
}) {
  return (
    <div className="error-diagnostic">
      <p>{diagnostic.summary}</p>
      <div>
        <span>{t("likelyCause")}</span>
        <strong>{diagnostic.likely_cause}</strong>
      </div>
      <div>
        <span>{t("recommendedFix")}</span>
        <strong>{diagnostic.recommended_fix}</strong>
      </div>
    </div>
  );
}

function isErrorDiagnostic(value: unknown): value is ErrorDiagnostic {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as ErrorDiagnostic).summary === "string" &&
    typeof (value as ErrorDiagnostic).likely_cause === "string" &&
    typeof (value as ErrorDiagnostic).recommended_fix === "string"
  );
}

/* ===== Permission Dialog ===== */
function PermissionDialog({
  event,
  onRespond,
}: {
  event?: RuntimeEvent;
  onRespond: (allow: boolean, alwaysAllowSession: boolean) => void;
}) {
  if (!event) return null;
  const review = derivePermissionReview(event);
  if (!review) return null;
  return (
    <div
      className={
        review.dangerous
          ? "permission permission-popover dangerous-permission"
          : "permission permission-popover"
      }
      role="dialog"
      aria-label={t("permission")}
    >
      <div className="permission-head">
        <div>
          <div className="label">{t("permission")}</div>
          <h2>{permissionTitle(review.action)}</h2>
          <p>{permissionDetail(review)}</p>
        </div>
        <span className={review.dangerous ? "risk high-risk" : "risk"}>
          {review.dangerous ? t("riskDangerous") : review.risk}
        </span>
      </div>
      <div className="permission-grid">
        <span>{t("action")}</span>
        <strong>{review.action}</strong>
        <span>{t("risk")}</span>
        <strong>{review.risk}</strong>
        <span>{t("affected")}</span>
        <strong>{review.affected || t("empty")}</strong>
        <span>{t("reason")}</span>
        <strong>{review.reason || t("empty")}</strong>
      </div>
      <details className="permission-payload">
        <summary>{t("showDetails")}</summary>
        <pre className="json">{JSON.stringify(review.payload, null, 2)}</pre>
      </details>
      <div className="row">
        <button
          type="button"
          className="command"
          onClick={() => onRespond(true, false)}
        >
          {t("allow")}
        </button>
        <button
          type="button"
          className="command"
          onClick={() => onRespond(true, true)}
        >
          {t("sessionAllow")}
        </button>
        <button
          type="button"
          className="command danger"
          onClick={() => onRespond(false, false)}
        >
          {t("deny")}
        </button>
      </div>
    </div>
  );
}

function permissionTitle(action: string) {
  return `${t("permissionRequestTitle")} ${action}`;
}

function permissionDetail(review: ReturnType<typeof derivePermissionReview>) {
  if (!review) return "";
  if (review.affected && review.reason) {
    return `${review.reason} ${t("permissionAffects")} ${review.affected}`;
  }
  return review.reason || review.affected || t("permissionReviewPrompt");
}

/* ===== Remaining components (unchanged) ===== */

function FilesPanel({
  currentDirectory,
  currentFile,
  files,
  onOpen,
}: {
  currentDirectory: string;
  currentFile: string;
  files: FileEntry[];
  onOpen: (file: FileEntry) => void;
}) {
  const parent = parentDirectory(currentDirectory);
  return (
    <Panel title={t("files")} className="files-panel">
      <div className="file-browser-header">
        <div>
          <div className="label">{t("currentDirectory")}</div>
          <div className="path">{currentDirectory}</div>
        </div>
        {parent ? (
          <button
            type="button"
            className="command compact-command"
            onClick={() =>
              onOpen({ path: parent, name: "..", directory: true })
            }
          >
            ..
          </button>
        ) : null}
      </div>
      <List
        items={files}
        empty={t("empty")}
        render={(file) => (
          <button
            key={file.path}
            type="button"
            aria-label={`${file.directory ? t("folder") : t("file")} ${file.name}`}
            className={[
              "item",
              "file-item",
              file.directory ? "directory-item" : "document-item",
              currentFile === file.path ? "selected" : "",
            ]
              .filter(Boolean)
              .join(" ")}
            onClick={() => onOpen(file)}
          >
            <span className="file-mark">
              {file.directory ? t("folder") : t("file")}
            </span>
            <span className="item-title">{file.name}</span>
          </button>
        )}
      />
    </Panel>
  );
}

function ChangesPanel({
  currentFile,
  review,
  fileItems,
  checkpoints,
  onFileDraft,
  onPreviewDiff,
  onSaveFile,
  onRestoreCheckpoint,
}: {
  currentFile: string;
  review: FileReviewState;
  fileItems: RunTimelineItem[];
  checkpoints: Checkpoint[];
  onFileDraft: (value: string) => void;
  onPreviewDiff: () => void;
  onSaveFile: () => void;
  onRestoreCheckpoint: (id: string) => void;
}) {
  return (
    <>
      <Panel title={t("changes")} className="changes-events">
        <List
          items={fileItems}
          empty={t("empty")}
          render={(item) => (
            <div key={item.id} className="event">
              <div className="item-title">{item.title}</div>
              <div className="item-meta">{item.detail}</div>
            </div>
          )}
        />
      </Panel>
      <Panel title={t("fileReview")} className="review-panel">
        <div className="review-header review-header-sticky">
          <div>
            <div className="item-title">{currentFile || t("editor")}</div>
            <div className="item-meta">hash: {review.hash || "<none>"}</div>
          </div>
          <div className="review-status">
            <span className="label">{t("saveState")}</span>
            <span
              className={
                review.dirty ? "status-pill status-running" : "status-pill"
              }
            >
              {review.dirty ? t("dirty") : t("clean")}
            </span>
          </div>
        </div>
        {review.error ? (
          <div className="error inline-error">{review.error}</div>
        ) : null}
        <textarea
          className="file-content"
          spellCheck={false}
          value={review.draft}
          onChange={(event) => onFileDraft(event.target.value)}
        />
        <div className="row">
          <button
            type="button"
            className="command"
            onClick={onPreviewDiff}
            disabled={!currentFile}
          >
            {t("diff")}
          </button>
          <button
            type="button"
            className="command"
            onClick={onSaveFile}
            disabled={!currentFile || review.saving}
          >
            {t("save")}
          </button>
        </div>
        {review.diff ? (
          <DiffView diff={review.diff} />
        ) : (
          <div className="diff-empty">{t("noDiff")}</div>
        )}
      </Panel>
      <Panel title={t("checkpoints")}>
        <List
          items={checkpoints}
          empty={t("empty")}
          render={(checkpoint) => (
            <button
              key={checkpoint.id}
              type="button"
              className="item"
              onClick={() => onRestoreCheckpoint(checkpoint.id)}
            >
              <span className="item-title">
                {checkpoint.label || checkpoint.id.slice(0, 8)}
              </span>
              <span className="item-meta">
                {checkpoint.trigger} / {checkpoint.message_count} msg
              </span>
            </button>
          )}
        />
      </Panel>
    </>
  );
}

function DiffView({ diff }: { diff: string }) {
  return (
    <pre className="diff diff-review" aria-label={t("diff")}>
      {diff.split(/\r?\n/).map((line, index) => (
        <span
          key={`${index}-${line}`}
          className={`diff-line ${diffLineClass(line)}`}
        >
          {line || " "}
        </span>
      ))}
    </pre>
  );
}

function diffLineClass(line: string) {
  if (line.startsWith("+") && !line.startsWith("+++")) return "diff-add";
  if (line.startsWith("-") && !line.startsWith("---")) return "diff-remove";
  if (line.startsWith("@@")) return "diff-hunk";
  return "diff-context";
}

function TerminalPanel({ items }: { items: RunTimelineItem[] }) {
  const entries = items.slice(-80).reverse();
  return (
    <Panel title={t("terminal")} className="terminal-panel">
      <List
        items={entries}
        empty={t("empty")}
        render={(item) => (
          <div
            key={item.id}
            className={`terminal-row terminal-${item.kind} ${item.status ? `terminal-status-${item.status}` : ""}`}
          >
            <span className="terminal-marker" aria-hidden="true" />
            <div className="terminal-main">
              <div className="terminal-title">
                <span className="item-title">{item.title}</span>
                {item.status ? (
                  <span className={`status-pill status-${item.status}`}>
                    {item.status}
                  </span>
                ) : null}
              </div>
              <div className="terminal-meta">
                <span>{item.kind}</span>
                {item.cwd ? <span>{item.cwd}</span> : null}
                {typeof item.exit_code === "number" ? (
                  <span>exit {item.exit_code}</span>
                ) : null}
                {typeof item.duration_ms === "number" ? (
                  <span>{item.duration_ms}ms</span>
                ) : null}
              </div>
              <pre className="json terminal-detail">{item.detail}</pre>
            </div>
          </div>
        )}
      />
    </Panel>
  );
}

function LogsPanel({
  logs,
  selectedPath,
  content,
  onOpen,
}: {
  logs: LogEntry[];
  selectedPath: string;
  content: string;
  onOpen: (path: string) => void;
}) {
  return (
    <Panel title={t("logs")}>
      <List
        items={logs}
        empty={t("empty")}
        render={(log) => (
          <button
            key={log.path}
            type="button"
            className={selectedPath === log.path ? "item selected" : "item"}
            onClick={() => onOpen(log.path)}
          >
            <span className="item-title">
              {log.kind}: {log.name}
            </span>
          </button>
        )}
      />
      {content ? <pre className="log-content">{content}</pre> : null}
    </Panel>
  );
}

function SettingsPanel({
  app,
  modelDraft,
  permissionDraft,
  onModelDraft,
  onPermissionDraft,
  onSave,
}: {
  app:
    | {
        project_path: string;
        logs_dir: string;
        crash_dir: string;
        app_version: string;
      }
    | undefined;
  modelDraft: string;
  permissionDraft: PermissionMode;
  onModelDraft: (value: string) => void;
  onPermissionDraft: (value: PermissionMode) => void;
  onSave: () => void;
}) {
  return (
    <Panel title={t("settings")}>
      <label className="field">
        <span>{t("model")}</span>
        <input
          value={modelDraft}
          onChange={(event) => onModelDraft(event.target.value)}
        />
      </label>
      <label className="field">
        <span>{t("permissionMode")}</span>
        <select
          value={permissionDraft}
          onChange={(event) =>
            onPermissionDraft(event.target.value as PermissionMode)
          }
        >
          <option value="ask">ask</option>
          <option value="plan">plan</option>
          <option value="auto">auto</option>
        </select>
      </label>
      <div className="settings-grid">
        <span>{t("project")}</span>
        <strong>{app?.project_path ?? "<none>"}</strong>
        <span>{t("logs")}</span>
        <strong>{app?.logs_dir ?? "<none>"}</strong>
        <span>Version</span>
        <strong>{app?.app_version ?? "<none>"}</strong>
      </div>
      <button type="button" className="command" onClick={onSave}>
        {t("save")}
      </button>
    </Panel>
  );
}

function DiagnosticsPanel({
  report,
  onRefresh,
  onTest,
  onCalibrate,
}: {
  report: ReturnType<ApiClient["getModelDiagnostics"]> extends Promise<infer T>
    ? T | undefined
    : never;
  onRefresh: () => void;
  onTest: () => Promise<unknown>;
  onCalibrate: () => Promise<unknown>;
}) {
  return (
    <Panel title={t("diagnostics")}>
      {!report ? (
        <div className="muted">{t("empty")}</div>
      ) : (
        <>
          <div className="item-meta">
            profile: {report.active_profile ?? "<none>"}
          </div>
          <div className="item-meta">model: {report.resolved_model}</div>
          <div className="item-meta">api: {report.api_base ?? "<default>"}</div>
          <div className="item-meta">
            credential: {report.credential_source}
          </div>
          <List
            items={report.diagnostics}
            empty={t("empty")}
            render={(diagnostic) => (
              <div
                key={`${diagnostic.severity}-${diagnostic.code}`}
                className="event"
              >
                <div className="item-title">
                  {diagnostic.severity}: {diagnostic.code}
                </div>
                <div className="item-meta">{diagnostic.summary}</div>
                <div className="muted">{diagnostic.recommended_fix}</div>
              </div>
            )}
          />
        </>
      )}
      <div className="row">
        <button type="button" className="command" onClick={onRefresh}>
          {t("refresh")}
        </button>
        <button type="button" className="command" onClick={() => void onTest()}>
          Test
        </button>
        <button
          type="button"
          className="command"
          onClick={() => void onCalibrate()}
        >
          {t("calibrate")}
        </button>
      </div>
    </Panel>
  );
}

/* ===== Utilities ===== */
