import type { RunTraceView } from "../domain/run-trace";

export function streamingTextLooksLikeToolDraft(text: string) {
  const normalized = text.trim();
  if (!normalized) return false;

  const hasKnownToolName = /["'](?:read_file|write_file|edit_file|apply_patch|run_command|project_graph|find_files|search_files|symbol_search|list_directory|search_research|search_open_source|search_browser_open_source|search_provider_status|search_extract_structured|search_crawl_site|web_research|web_source_open|web_open_page_browser|web_provider_status|web_search|fetch_url)["']/.test(
    normalized,
  );
  const hasToolName = /["']name["']\s*:\s*["'][a-zA-Z_][\w.-]*["']/.test(
    normalized,
  );
  const hasArguments = /["']arguments["']\s*:/.test(normalized);
  if (hasToolName && (hasArguments || hasKnownToolName)) return true;

  if (
    /["']tool_calls?["']\s*:/.test(normalized) &&
    /["'](?:function|arguments|name)["']\s*:/.test(normalized)
  ) {
    return true;
  }

  return hasKnownToolName && hasArguments;
}

export function streamingTextLooksLikeRunProgress(text: string) {
  const normalized = text.trim();
  if (!normalized) return false;
  if (streamingTextLooksLikeToolDraft(normalized)) return true;
  if (normalized.includes("?") || normalized.includes("？")) return false;
  if (normalized.length > 420) return false;

  const lower = normalized.toLowerCase();
  const englishIntent = containsAny(lower, [
    "i'll",
    "i will",
    "i'm going to",
    "i am going to",
    "let me",
    "starting",
    "first,",
    "next,",
    "now i'll",
    "now i will",
  ]);
  const englishAction = containsAny(lower, [
    "inspect",
    "check",
    "read",
    "open",
    "list",
    "search",
    "run",
    "execute",
    "modify",
    "edit",
    "write",
    "create",
    "update",
    "test",
    "build",
    "look at",
    "patch",
    "fix",
    "add",
    "verify",
    "review",
    "analyze",
  ]);

  const chineseIntent = containsAny(normalized, [
    "我将",
    "我先",
    "首先",
    "接下来",
    "下一步",
    "让我",
    "现在我",
    "我来",
    "开始",
    "继续",
  ]);
  const chineseAction = containsAny(normalized, [
    "分析",
    "检查",
    "查看",
    "读取",
    "打开",
    "搜索",
    "查找",
    "运行",
    "执行",
    "修改",
    "编辑",
    "写入",
    "创建",
    "更新",
    "测试",
    "构建",
    "定位",
    "验证",
  ]);

  return (englishIntent && englishAction) || (chineseIntent && chineseAction);
}

export function streamingTextLooksLikeFinalAnswer(text: string) {
  return text.trim().length > 0 && !streamingTextLooksLikeRunProgress(text);
}

export function streamingTextIsRunProgressForTrace(
  text: string,
  trace: RunTraceView,
) {
  if (!text.trim()) return false;
  if (streamingTextLooksLikeToolDraft(text)) return true;
  if (trace.finalStep?.status === "running") return false;
  if (trace.active && traceHasRunningWork(trace)) return true;
  return trace.active && streamingTextLooksLikeRunProgress(text);
}

export function streamingTextIsFinalAnswerForTrace(
  text: string,
  trace: RunTraceView,
) {
  if (!text.trim()) return false;
  if (streamingTextLooksLikeToolDraft(text)) return false;
  if (trace.finalStep?.status === "running") return true;
  if (trace.active && traceHasRunningWork(trace)) return false;
  return streamingTextLooksLikeFinalAnswer(text);
}

function traceHasRunningWork(trace: RunTraceView) {
  return [...trace.steps, ...trace.permissions].some(
    (step) =>
      step.kind !== "thinking" &&
      (step.status === "running" || step.status === "queued" || step.status === "blocked"),
  );
}

function containsAny(haystack: string, needles: string[]) {
  return needles.some((needle) => haystack.includes(needle));
}
