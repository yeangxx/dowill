import { useState, useCallback, useRef, useMemo } from "react";
import type {
  TermTab,
  TermSplit,
  TermOutputLine,
  TermCommandEntry,
  TermProcess,
  TermQuickCommand,
  TermDiagnostic,
  TermCompletionItem,
  TermBookmark,
  TermMetrics,
  FileEntry,
  GitStatus,
  ErrorDiagnostic,
} from "../../types";
import type { ApiClient } from "../../ipc";
import { t } from "../../i18n";
import { detectFormat, highlightLine } from "./outputFormatter";

let _seq = 0;
function uid(prefix: string) {
  return `${prefix}-${++_seq}-${Date.now().toString(36)}`;
}

/* ---- simulated command executor ---- */

interface CmdResult {
  stdout: string;
  stderr: string;
  exitCode: number;
}

function looksLikeNaturalLanguage(input: string): boolean {
  // Contains CJK or reads like a sentence (no shell operators, spaces between words)
  if (/[\u4e00-\u9fff]/.test(input)) return true;
  if (/^[a-zA-Z]/.test(input) && input.split(/\s+/).length > 3 && !/[|;&$`>]/.test(input)) return true;
  return false;
}

/** Map of command → simulated output. Uses real API data where available. */
async function simulateCommand(
  command: string,
  cwd: string,
  api: ApiClient | undefined,
  files: FileEntry[],
  gitStatus: GitStatus | undefined,
): Promise<CmdResult> {
  const trimmed = command.trim();
  const parts = trimmed.split(/\s+/);
  const base = parts[0];

  switch (base) {
    case "clear":
      return { stdout: "__CLEAR__", stderr: "", exitCode: 0 };
    case "pwd":
      return { stdout: cwd, stderr: "", exitCode: 0 };
    case "echo":
      return { stdout: parts.slice(1).join(" "), stderr: "", exitCode: 0 };
    case "ls": {
      const target = parts[1] || cwd;
      try {
        if (api) {
          const entries = await api.listFiles(target);
          const lines = entries.map((e) =>
            `${e.directory ? "d" : "-"}  ${e.name}`
          );
          return { stdout: lines.join("\n") || "(empty)", stderr: "", exitCode: 0 };
        }
      } catch { /* fallback */ }
      return { stdout: "(no file access)", stderr: "", exitCode: 0 };
    }
    case "cat": {
      const filePath = parts[1];
      if (!filePath) return { stdout: "", stderr: "cat: missing file operand", exitCode: 1 };
      try {
        if (api) {
          const content = await api.readFile(filePath);
          return { stdout: content.content, stderr: "", exitCode: 0 };
        }
      } catch (e: unknown) {
        const msg = e instanceof Error ? e.message : String(e);
        return { stdout: "", stderr: `cat: ${filePath}: ${msg}`, exitCode: 1 };
      }
      return { stdout: "", stderr: "cat: no file access", exitCode: 1 };
    }
    case "git": {
      const sub = parts[1];
      if (sub === "status") {
        if (gitStatus && gitStatus.is_repo) {
          const lines: string[] = [];
          lines.push(`On branch ${gitStatus.branch}`);
          if (gitStatus.ahead > 0) lines.push(`Your branch is ahead by ${gitStatus.ahead} commit(s).`);
          if (gitStatus.behind > 0) lines.push(`Your branch is behind by ${gitStatus.behind} commit(s).`);
          if (gitStatus.staged.length > 0) {
            lines.push("\nStaged changes:");
            gitStatus.staged.forEach((e) => lines.push(`  ${e.status}  ${e.path}`));
          }
          if (gitStatus.unstaged.length > 0) {
            lines.push("\nUnstaged changes:");
            gitStatus.unstaged.forEach((e) => lines.push(`  ${e.status}  ${e.path}`));
          }
          if (gitStatus.untracked.length > 0) {
            lines.push("\nUntracked files:");
            gitStatus.untracked.forEach((p) => lines.push(`  ${p}`));
          }
          if (gitStatus.staged.length === 0 && gitStatus.unstaged.length === 0 && gitStatus.untracked.length === 0) {
            lines.push("nothing to commit, working tree clean");
          }
          return { stdout: lines.join("\n"), stderr: "", exitCode: 0 };
        }
        return { stdout: "", stderr: "fatal: not a git repository", exitCode: 128 };
      }
      if (sub === "branch") {
        if (gitStatus) return { stdout: `* ${gitStatus.branch}`, stderr: "", exitCode: 0 };
        return { stdout: "", stderr: "fatal: not a git repository", exitCode: 128 };
      }
      return { stdout: `(simulated) git ${parts.slice(1).join(" ")}`, stderr: "", exitCode: 0 };
    }
    case "cargo":
    case "npm":
    case "pnpm":
    case "yarn":
      return {
        stdout: `[simulated] ${trimmed}\n(Drag this project into OpenD for real command execution)\nDone in 0.5s`,
        stderr: "",
        exitCode: 0,
      };
    case "whoami":
      return { stdout: "user", stderr: "", exitCode: 0 };
    case "date":
      return { stdout: new Date().toString(), stderr: "", exitCode: 0 };
    case "uname":
      return { stdout: navigator.platform, stderr: "", exitCode: 0 };
    case "help":
      return {
        stdout: [
          "Available simulated commands:",
          "  ls [path]        - List files",
          "  cat <file>       - Read file content",
          "  pwd              - Print working directory",
          "  git status       - Show git status",
          "  git branch       - Show current branch",
          "  echo <text>      - Print text",
          "  clear            - Clear output",
          "  date             - Show current date/time",
          "  whoami           - Show current user",
          "  help             - Show this help",
          "",
          "Type natural language (Chinese or English) to generate commands via AI.",
          "Use Tab for smart completion.",
        ].join("\n"),
        stderr: "",
        exitCode: 0,
      };
    default:
      return {
        stdout: `bash: ${base}: command simulated\nType 'help' for available commands.`,
        stderr: "",
        exitCode: 0,
      };
  }
}

/* ---- NL → command mapping (local heuristics, no API needed) ---- */

function nlToCommand(input: string, cwd: string, gitStatus: GitStatus | undefined): string[] {
  const lower = input.toLowerCase();

  // Chinese patterns
  if (/查看|列出|显示/.test(lower) && /文件|目录/.test(lower)) return ["ls -la"];
  if (/当前.*目录|在.*哪/.test(lower)) return ["pwd"];
  if (/git.*状态|仓库.*状态/.test(lower)) return ["git status"];
  if (/当前.*分支/.test(lower)) return ["git branch"];
  if (/构建|编译|build/.test(lower)) return ["cargo build"];
  if (/运行|跑/.test(lower) && /测试|test/.test(lower)) return ["cargo test"];
  if (/测试/.test(lower)) return ["cargo test"];
  if (/格式化|fmt/.test(lower)) return ["cargo fmt"];
  if (/检查|lint|clippy/.test(lower)) return ["cargo clippy -- -D warnings"];
  if (/运行|启动|run/.test(lower) && !/测试/.test(lower)) return ["cargo run"];
  if (/清理|clean/.test(lower)) return ["cargo clean"];
  if (/安装.*依赖|install.*dep/.test(lower)) return ["cargo build"];
  if (/提交|commit/.test(lower)) {
    if (gitStatus?.staged.length) return ["git commit"];
    return ["git add .", "git commit"];
  }
  if (/推送|push/.test(lower)) return ["git push"];
  if (/拉取|pull/.test(lower)) return ["git pull"];
  if (/日志|log/.test(lower) && /git/.test(lower)) return ["git log --oneline -20"];

  // English patterns
  if (/list\s*(all\s*)?files?/.test(lower)) return ["ls -la"];
  if (/what.*(dir|folder|cwd|path)/.test(lower)) return ["pwd"];
  if (/git\s*status/.test(lower)) return ["git status"];
  if (/current\s*branch/.test(lower)) return ["git branch"];
  if (/build|compile/.test(lower)) return ["cargo build"];
  if (/run\s*test/.test(lower)) return ["cargo test"];
  if (/test/.test(lower)) return ["cargo test"];
  if (/format|fmt/.test(lower)) return ["cargo fmt"];
  if (/lint|check|clippy/.test(lower)) return ["cargo clippy -- -D warnings"];
  if (/run|start|launch/.test(lower) && !/test/.test(lower)) return ["cargo run"];
  if (/clean/.test(lower)) return ["cargo clean"];
  if (/commit/.test(lower)) return ["git add .", "git commit"];
  if (/push/.test(lower)) return ["git push"];
  if (/pull/.test(lower)) return ["git pull"];

  return [];
}

/* ---- Dynamic quick commands based on project context ---- */

function detectQuickCommands(
  files: FileEntry[],
  _gitStatus: GitStatus | undefined,
): TermQuickCommand[] {
  const cmds: TermQuickCommand[] = [];
  const hasCargo = files.some((f) => f.name === "Cargo.toml");
  const hasPackageJson = files.some((f) => f.name === "package.json");
  const hasGo = files.some((f) => f.name === "go.mod");
  const hasMakefile = files.some((f) => f.name === "Makefile" || f.name === "makefile");

  if (hasCargo) {
    cmds.push(
      { id: "qc-cb", label: "cargo build", command: "cargo build", detected: true },
      { id: "qc-ct", label: "cargo test", command: "cargo test", detected: true },
      { id: "qc-cr", label: "cargo run", command: "cargo run", detected: true },
      { id: "qc-cc", label: "cargo clippy", command: "cargo clippy -- -D warnings", detected: true },
      { id: "qc-cf", label: "cargo fmt", command: "cargo fmt --all --check", detected: true },
    );
  }
  if (hasPackageJson) {
    cmds.push(
      { id: "qc-ni", label: "npm install", command: "npm install", detected: true },
      { id: "qc-nb", label: "npm run build", command: "npm run build", detected: true },
      { id: "qc-nt", label: "npm test", command: "npm test", detected: true },
      { id: "qc-nd", label: "npm run dev", command: "npm run dev", detected: true },
    );
  }
  if (hasGo) {
    cmds.push(
      { id: "qc-gb", label: "go build", command: "go build ./...", detected: true },
      { id: "qc-gt", label: "go test", command: "go test ./...", detected: true },
    );
  }
  if (hasMakefile) {
    cmds.push({ id: "qc-mk", label: "make", command: "make", detected: true });
  }
  // Universal
  cmds.push(
    { id: "qc-gs", label: "git status", command: "git status", detected: true },
    { id: "qc-clear", label: t("termOutputClear"), command: "clear", detected: false },
  );
  return cmds;
}

/* ---- Smart completion ---- */

function computeCompletions(
  input: string,
  history: TermCommandEntry[],
  files: FileEntry[],
): TermCompletionItem[] {
  if (!input.trim()) return [];
  const lower = input.toLowerCase();
  const seen = new Set<string>();
  const results: TermCompletionItem[] = [];

  // History matches
  for (const entry of history) {
    if (entry.command.toLowerCase().startsWith(lower) && !seen.has(entry.command)) {
      seen.add(entry.command);
      results.push({ text: entry.command, kind: "history", detail: entry.cwd });
    }
    if (results.length >= 8) break;
  }

  // File path completion
  const lastWord = input.split(/\s+/).pop() || "";
  if (lastWord.length > 0) {
    for (const f of files) {
      if (f.name.toLowerCase().startsWith(lastWord.toLowerCase()) && !seen.has(f.name)) {
        seen.add(f.name);
        results.push({ text: input.replace(/\S*$/, f.name), kind: "path", detail: f.directory ? "dir" : "file" });
      }
      if (results.length >= 14) break;
    }
  }

  // Common commands
  const common = [
    "cargo build", "cargo test", "cargo run", "cargo clippy", "cargo fmt", "cargo check",
    "git status", "git add .", "git commit", "git push", "git pull", "git diff", "git log",
    "npm run build", "npm test", "npm run dev", "npm install",
    "pnpm build", "pnpm test",
  ];
  for (const cmd of common) {
    if (cmd.toLowerCase().startsWith(lower) && !seen.has(cmd)) {
      seen.add(cmd);
      results.push({ text: cmd, kind: "command" });
    }
    if (results.length >= 18) break;
  }

  // Flags
  if (input.includes(" ") && lastWord.startsWith("-")) {
    const flags = ["--all", "--release", "--verbose", "--check", "--help", "-D warnings"];
    for (const f of flags) {
      if (f.toLowerCase().startsWith(lastWord.toLowerCase()) && !seen.has(f)) {
        seen.add(f);
        results.push({ text: input.replace(/\S*$/, f), kind: "flag" });
      }
    }
  }

  return results;
}

/* ===== Hook ===== */

export interface TerminalEngineOptions {
  cwd: string;
  gitStatus?: GitStatus;
  files: FileEntry[];
  errorDiagnostic?: ErrorDiagnostic;
  api?: ApiClient;
}

export function useTerminalEngine(opts: TerminalEngineOptions) {
  const { cwd, gitStatus, files, errorDiagnostic, api } = opts;

  const createTab = useCallback(
    (tabCwd?: string): TermTab => ({
      id: uid("tab"),
      label: (tabCwd ?? cwd).split(/[/\\]/).pop() || "terminal",
      cwd: tabCwd ?? cwd,
      lines: [
        {
          id: uid("line"),
          type: "system",
          text: `Terminal ready — ${tabCwd ?? cwd}\nType 'help' for available commands, or describe what you want in natural language.`,
          timestamp: Date.now(),
        },
      ],
      history: [],
      process: null,
      createdAt: Date.now(),
    }),
    [cwd],
  );

  const createSplit = useCallback(
    (splitCwd?: string): TermSplit => {
      const tab = createTab(splitCwd);
      return { id: uid("split"), tabs: [tab], activeTabId: tab.id };
    },
    [createTab],
  );

  const [splits, setSplits] = useState<TermSplit[]>(() => [createSplit()]);
  const [activeSplitId, setActiveSplitId] = useState<string>(() => splits[0].id);
  const [nlDraft, setNlDraft] = useState("");
  const [nlGenerating, setNlGenerating] = useState(false);
  const [nlSuggestions, setNlSuggestions] = useState<string[]>([]);
  const [bookmarks, setBookmarks] = useState<TermBookmark[]>([]);
  const [sidePanel, setSidePanel] = useState<"history" | "processes" | "monitor" | "bookmarks" | null>(null);
  const [diagOpen, setDiagOpen] = useState(false);
  const [metrics, setMetrics] = useState<TermMetrics[]>([]);

  const pidCounter = useRef(1000);

  const activeSplit = splits.find((s) => s.id === activeSplitId) || splits[0];

  const updateTab = useCallback((splitId: string, tabId: string, updater: (tab: TermTab) => TermTab) => {
    setSplits((prev) =>
      prev.map((s) =>
        s.id === splitId
          ? { ...s, tabs: s.tabs.map((t) => (t.id === tabId ? updater(t) : t)) }
          : s,
      ),
    );
  }, []);

  /* ---- Tab management ---- */
  const addTab = useCallback(
    (splitId: string) => {
      const tab = createTab();
      setSplits((prev) =>
        prev.map((s) =>
          s.id === splitId
            ? { ...s, tabs: [...s.tabs, tab], activeTabId: tab.id }
            : s,
        ),
      );
    },
    [createTab],
  );

  const closeTab = useCallback((splitId: string, tabId: string) => {
    setSplits((prev) =>
      prev.map((s) => {
        if (s.id !== splitId) return s;
        const remaining = s.tabs.filter((t) => t.id !== tabId);
        if (remaining.length === 0) return s;
        return { ...s, tabs: remaining, activeTabId: s.activeTabId === tabId ? remaining[0].id : s.activeTabId };
      }),
    );
  }, []);

  const selectTab = useCallback((splitId: string, tabId: string) => {
    setSplits((prev) =>
      prev.map((s) => (s.id === splitId ? { ...s, activeTabId: tabId } : s)),
    );
  }, []);

  /* ---- Split management ---- */
  const splitRight = useCallback(() => {
    const newSplit = createSplit();
    setSplits((prev) => [...prev, newSplit]);
    setActiveSplitId(newSplit.id);
  }, [createSplit]);

  const closeSplit = useCallback(
    (splitId: string) => {
      setSplits((prev) => {
        if (prev.length <= 1) return prev;
        const next = prev.filter((s) => s.id !== splitId);
        if (activeSplitId === splitId) setActiveSplitId(next[0].id);
        return next;
      });
    },
    [activeSplitId],
  );

  /* ---- Command execution ---- */
  const executeCommand = useCallback(
    async (command: string, splitId: string, tabId: string) => {
      const startTime = Date.now();
      const cmdLine: TermOutputLine = {
        id: uid("line"),
        type: "command",
        text: command,
        timestamp: startTime,
      };

      // Add command line to output
      updateTab(splitId, tabId, (tab) => ({
        ...tab,
        lines: [...tab.lines, cmdLine],
      }));

      // Execute
      const result = await simulateCommand(command, cwd, api, files, gitStatus);
      const duration = Date.now() - startTime;

      if (result.stdout === "__CLEAR__") {
        updateTab(splitId, tabId, (tab) => ({ ...tab, lines: [] }));
        return;
      }

      const newLines: TermOutputLine[] = [];

      if (result.stdout) {
        const fmt = detectFormat(result.stdout);
        const highlights = result.exitCode !== 0 ? highlightLine(result.stdout) : undefined;
        newLines.push({
          id: uid("line"),
          type: "stdout",
          text: result.stdout,
          timestamp: Date.now(),
          format: fmt,
          collapsible: result.stdout.split("\n").length > 8,
          collapsed: result.stdout.split("\n").length > 20,
          highlights,
        });
      }
      if (result.stderr) {
        newLines.push({
          id: uid("line"),
          type: "stderr",
          text: result.stderr,
          timestamp: Date.now(),
          highlights: highlightLine(result.stderr),
        });
      }

      // Update tab with output and history
      updateTab(splitId, tabId, (tab) => {
        const historyEntry: TermCommandEntry = {
          id: uid("cmd"),
          command,
          cwd,
          timestamp: startTime,
          exitCode: result.exitCode,
          durationMs: duration,
          bookmarked: false,
        };
        return {
          ...tab,
          lines: [...tab.lines, ...newLines],
          history: [...tab.history, historyEntry],
        };
      });
    },
    [cwd, api, files, gitStatus, updateTab],
  );

  /* ---- NL → command ---- */
  const handleNlInput = useCallback(
    (text: string) => {
      const suggestions = nlToCommand(text, cwd, gitStatus);
      setNlSuggestions(suggestions);
      setNlDraft(text);
      setNlGenerating(false);
    },
    [cwd, gitStatus],
  );

  const applyNlCommand = useCallback(
    (cmd: string) => {
      const split = activeSplit;
      const tab = split?.tabs.find((t) => t.id === split.activeTabId);
      if (tab) {
        void executeCommand(cmd, split.id, tab.id);
      }
      setNlSuggestions([]);
      setNlDraft("");
    },
    [activeSplit, executeCommand],
  );

  /* ---- Diagnostics ---- */
  const diagnostics = useMemo((): TermDiagnostic[] => {
    const diags: TermDiagnostic[] = [];
    if (errorDiagnostic) {
      diags.push({
        id: "err-diag",
        severity: "error",
        source: "agent",
        message: errorDiagnostic.summary,
        detail: `${errorDiagnostic.likely_cause}\n\n${errorDiagnostic.recommended_fix}`,
        timestamp: Date.now(),
      });
    }
    // Scan active tab output for errors
    const tab = activeSplit?.tabs.find((t) => t.id === activeSplit.activeTabId);
    if (tab) {
      for (const line of tab.lines) {
        if (line.type === "stderr") {
          diags.push({
            id: line.id,
            severity: "error",
            source: "command",
            message: line.text.split("\n")[0],
            detail: line.text,
            suggestedCommand: undefined,
            timestamp: line.timestamp,
          });
        }
      }
    }
    return diags;
  }, [errorDiagnostic, activeSplit]);

  /* ---- Bookmarks ---- */
  const addBookmark = useCallback((label: string, commands: string[]) => {
    setBookmarks((prev) => [
      ...prev,
      { id: uid("bm"), label, cwd, commands, createdAt: Date.now() },
    ]);
  }, [cwd]);

  const deleteBookmark = useCallback((id: string) => {
    setBookmarks((prev) => prev.filter((b) => b.id !== id));
  }, []);

  const restoreBookmark = useCallback(
    (bookmark: TermBookmark) => {
      const split = activeSplit;
      const tab = split?.tabs.find((t) => t.id === split.activeTabId);
      if (tab) {
        for (const cmd of bookmark.commands) {
          void executeCommand(cmd, split.id, tab.id);
        }
      }
    },
    [activeSplit, executeCommand],
  );

  const toggleBookmark = useCallback(
    (splitId: string, tabId: string, cmdId: string) => {
      updateTab(splitId, tabId, (tab) => ({
        ...tab,
        history: tab.history.map((h) =>
          h.id === cmdId ? { ...h, bookmarked: !h.bookmarked } : h,
        ),
      }));
    },
    [updateTab],
  );

  /* ---- Process simulation (for demo) ---- */
  const simulatedProcesses = useMemo((): TermProcess[] => {
    const procs: TermProcess[] = [];
    for (const split of splits) {
      for (const tab of split.tabs) {
        if (tab.process) procs.push(tab.process);
      }
    }
    // Add a simulated process for the active run
    if (splits.length > 0) {
      procs.push({
        id: uid("proc"),
        pid: pidCounter.current++,
        command: "agent-run",
        cwd,
        startTime: Date.now() - 30000,
        status: "running",
      });
    }
    return procs;
  }, [splits, cwd]);

  /* ---- Metrics simulation ---- */
  const latestMetrics = useMemo((): TermMetrics => ({
    timestamp: Date.now(),
    cpuPercent: Math.round(15 + Math.random() * 30),
    memMB: Math.round(200 + Math.random() * 150),
  }), []);

  /* ---- Dynamic quick commands ---- */
  const quickCommands = useMemo(
    () => detectQuickCommands(files, gitStatus),
    [files, gitStatus],
  );

  /* ---- Completion ---- */
  const getCompletions = useCallback(
    (input: string): TermCompletionItem[] => {
      const tab = activeSplit?.tabs.find((t) => t.id === activeSplit.activeTabId);
      return computeCompletions(input, tab?.history ?? [], files);
    },
    [activeSplit, files],
  );

  /* ---- Toggle line collapse ---- */
  const toggleCollapse = useCallback(
    (splitId: string, tabId: string, lineId: string) => {
      updateTab(splitId, tabId, (tab) => ({
        ...tab,
        lines: tab.lines.map((l) =>
          l.id === lineId ? { ...l, collapsed: !l.collapsed } : l,
        ),
      }));
    },
    [updateTab],
  );

  /* ---- Drag & drop handler ---- */
  const handleDrop = useCallback(
    (e: React.DragEvent, splitId: string, tabId: string) => {
      e.preventDefault();
      const droppedFiles = Array.from(e.dataTransfer.files);
      if (droppedFiles.length > 0) {
        const cmd = droppedFiles.map((f) => f.name).join(" ");
        void executeCommand(`echo "Dropped: ${cmd}"`, splitId, tabId);
      }
    },
    [executeCommand],
  );

  return {
    // State
    splits,
    activeSplitId,
    activeSplit,
    quickCommands,
    diagnostics,
    bookmarks,
    sidePanel,
    diagOpen,
    nlDraft,
    nlGenerating,
    nlSuggestions,
    simulatedProcesses,
    latestMetrics,
    metrics,

    // Actions
    setActiveSplitId,
    addTab,
    closeTab,
    selectTab,
    splitRight,
    closeSplit,
    executeCommand,
    toggleCollapse,
    getCompletions,
    handleNlInput,
    applyNlCommand,
    addBookmark,
    deleteBookmark,
    restoreBookmark,
    toggleBookmark,
    setSidePanel,
    setDiagOpen,
    handleDrop,
  };
}
