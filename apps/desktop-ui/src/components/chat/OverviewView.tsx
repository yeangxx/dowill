import type React from "react";
import { Fragment, useState } from "react";
import { FileText, Paperclip, Send, X } from "lucide-react";
import { t } from "../../i18n";
import { Panel } from "../common/Panel";
import { TaskProgress } from "../inspector/TaskProgress";
import { Button, IconButton, Input, Textarea } from "../ui";
import { ChatMessage } from "./ChatMessage";
import { MessageBookmarks } from "./MessageBookmarks";
import { StreamingText } from "./StreamingText";
import { ChatTimeline } from "../../features/chat-runtime";
import type { RuntimeProjectionState } from "../../features/chat-runtime";
import type {
  AgentRunView,
  AuthorizationLevel,
  ErrorDiagnostic,
  PendingAttachment,
  RunTimelineItem,
  SessionMessage,
  TaskPlan,
  LiveRunActivity,
  LiveRunView,
  UserActivityView,
} from "../../types";

export function OverviewView({
  messages,
  runView,
  plan,
  verification,
  timelineItems,
  userActivityView,
  liveRunView,
  runInProgress,
  composerValue,
  busy,
  error,
  errorDiagnostic,
  onComposerChange,
  onSubmit,
  onAttachFiles,
  pendingAttachments,
  onRemoveAttachment,
  onDropAttachments,
  onCreatePlan,
  composerRef,
  draftTask,
  chatScrollRef,
  onChatScroll,
  streamingText,
  runtimeProjection,
  authorizationLevel,
}: {
  messages: SessionMessage[];
  runView: AgentRunView;
  plan?: TaskPlan;
  verification: AgentRunView["verification"];
  timelineItems: RunTimelineItem[];
  userActivityView: UserActivityView;
  liveRunView: LiveRunView;
  runInProgress: boolean;
  composerValue: string;
  busy: boolean;
  error: string;
  errorDiagnostic: unknown;
  onComposerChange: (value: string) => void;
  onSubmit: (event: React.FormEvent<HTMLFormElement>) => void;
  onAttachFiles: () => void;
  pendingAttachments: PendingAttachment[];
  onRemoveAttachment: (path: string) => void;
  onDropAttachments: (files: FileList) => void;
  onCreatePlan: (goal: string) => Promise<void>;
  composerRef: React.RefObject<HTMLTextAreaElement | null>;
  draftTask: boolean;
  chatScrollRef: React.RefObject<HTMLDivElement | null>;
  onChatScroll: (event: React.UIEvent<HTMLDivElement>) => void;
  streamingText: string;
  runtimeProjection: RuntimeProjectionState;
  authorizationLevel?: AuthorizationLevel;
}) {
  const [goal, setGoal] = useState("");
  const steps = plan?.steps ?? [];
  const activity = agentActivityCopy(runView);
  const overviewDetail = runOverviewDetail(runView, plan);
  const summaryTitle = runSummaryTitle(runView, plan, activity.title);
  const summaryEyebrow = runSummaryEyebrow(runView);
  const summaryStatusLabel = runSummaryStatusLabel(runView);
  const recentActivity = (userActivityView.operations.length > 0
    ? userActivityView.operations
    : userActivityView.milestones)
    .slice(-6)
    .reverse();
  const changedFiles = timelineItems
    .filter((item) => item.kind === "file")
    .slice(-6)
    .reverse();
  const userMessageIndexes = messages.reduce<number[]>(
    (indexes, message, index) =>
      message.role === "user" ? [...indexes, index] : indexes,
    [],
  );
  const hasMessageBookmarks = userMessageIndexes.length > 1;
  const canSubmit =
    composerValue.trim().length > 0 || pendingAttachments.length > 0;
  const showLiveRunCard =
    (liveRunView.active ||
      liveRunView.terminalStatus === "failed" ||
      liveRunView.terminalStatus === "cancelled" ||
      runInProgress) &&
    (
      liveRunView.activities.length > 0 ||
      liveRunView.assistantDraft.trim().length > 0 ||
      liveRunView.summary.trim().length > 0 ||
      runInProgress
    );
  const runningProgressMessageIndex = showLiveRunCard
    ? lastAssistantMessageIndexAfterLatestUser(messages)
    : -1;
  const showStandaloneRunningProgress =
    showLiveRunCard && runningProgressMessageIndex < 0;
  const showRunSummary =
    messages.length > 0 ||
    showStandaloneRunningProgress ||
    Boolean(error) ||
    runView.status === "cancelled";

  async function submitPlan(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = goal.trim();
    if (!trimmed) return;
    await onCreatePlan(trimmed);
    setGoal("");
  }

  function handleKeyDown(event: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      if (canSubmit && !busy) {
        event.currentTarget.form?.requestSubmit();
      }
    }
  }

  function handleDrop(event: React.DragEvent<HTMLFormElement>) {
    if (event.dataTransfer.files.length === 0) return;
    event.preventDefault();
    onDropAttachments(event.dataTransfer.files);
  }

  const threadStatus = (
    <>
      {error && (
        <div className="thread-error">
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
    </>
  );

  return (
    <div
      className={`codex-chat overview-shell ${hasMessageBookmarks ? "has-message-bookmarks" : ""}`}
    >
      {showRunSummary ? (
        <details className={`run-details run-details-${runView.status}`}>
          <summary>
            <span className="run-summary-avatar-wrap" aria-hidden="true">
              <span className={`run-status-dot run-status-${runView.status}`} />
              <span className={`run-summary-avatar ${runInProgress ? "is-breathing" : ""}`}>
                D
              </span>
            </span>
            <span className="run-summary-main">
              <strong>{summaryTitle}</strong>
            </span>
            <span className="run-summary-side">
              <span className={`run-summary-status run-summary-status-${runView.status}`}>
                {summaryStatusLabel}
              </span>
              <span className="run-summary-meta">
                {steps.length} {t("tasks")} / {changedFiles.length} {t("files")}
              </span>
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
          <Panel title={t("currentStep")} className="overview-card current-step-card">
            <div className="current-heading">
              <div>
                <span className="current-heading-eyebrow">{summaryEyebrow}</span>
                <strong>{summaryTitle}</strong>
                <p>{overviewDetail}</p>
              </div>
              <span className={`current-pill current-pill-${runView.status}`}>
                {summaryStatusLabel}
              </span>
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
                <Input
                  value={goal}
                  onChange={(e) => setGoal(e.target.value)}
                  placeholder={t("planGoal")}
                />
              </label>
              <Button
                type="submit"
                variant="primary"
                disabled={busy || goal.trim().length === 0}
              >
                {t("create")}
              </Button>
            </form>
          </Panel>
          <Panel title={t("taskProgress")} className="overview-card">
            {recentActivity.length === 0 ? (
              <div className="muted">{t("empty")}</div>
            ) : (
              <div className="activity-list">
                {recentActivity.map((item, index) => (
                  <div
                    key={`${item.id}-${index}`}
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
          <Panel title={t("executionDetails")} className="overview-card">
            <details className="technical-details">
              <summary>{t("showTechnicalDetails")}</summary>
              {timelineItems.length === 0 ? (
                <div className="muted">{t("empty")}</div>
              ) : (
                <div className="debug-timeline">
                  {timelineItems
                    .slice()
                    .reverse()
                    .map((item) => (
                      <div key={item.id} className="debug-timeline-row">
                        <strong>{item.title}</strong>
                        <small>{debugItemDetail(item)}</small>
                      </div>
                    ))}
                </div>
              )}
            </details>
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
          <Panel title="Runtime timeline" className="overview-card">
            <ChatTimeline runtime={runtimeProjection} />
          </Panel>
          </section>
        </details>
      ) : null}

      <div className="codex-chat-messages">
        {messages.length === 0 ? (
          <div
            className="msg-bookmarks-content msg-bookmarks-content-empty"
            ref={chatScrollRef}
            onScroll={onChatScroll}
          >
            <div className="msg-thread-content">
              {threadStatus}
              <div className="codex-chat-empty">
                <strong>{t("newTask")}</strong>
              </div>
              {showStandaloneRunningProgress && (
                <RunLiveCard run={liveRunView} />
              )}
            </div>
          </div>
        ) : (
          <div className="msg-bookmarks-layout">
            <MessageBookmarks messages={messages} />
            <div
              className="msg-bookmarks-content"
              ref={chatScrollRef}
              onScroll={onChatScroll}
            >
              <div className="msg-thread-content">
                {threadStatus}
                {messages.map((message, index) => (
                  <Fragment key={message.timestamp}>
                    <ChatMessage message={message}>
                      {index === runningProgressMessageIndex ? (
                        <RunLiveInline run={liveRunView} authorizationLevel={authorizationLevel} />
                      ) : null}
                    </ChatMessage>
                  </Fragment>
                ))}
                {showStandaloneRunningProgress && (
                  <RunLiveCard run={liveRunView} />
                )}
                {streamingText && !showLiveRunCard && (
                  <article className="content-card content-card-assistant content-card-streaming">
                    <div className="content-card-header">
                      <div
                        className="content-card-agent-avatar"
                        aria-hidden="true"
                      >
                        D
                      </div>
                      <span className="content-card-agent-name">DoWill</span>
                    </div>
                    <div className="content-card-body">
                      <StreamingText text={streamingText} />
                    </div>
                  </article>
                )}
              </div>
            </div>
          </div>
        )}
      </div>

      <div className="codex-composer">
        <div className="codex-composer-shell">
          {pendingAttachments.length > 0 ? (
            <div className="composer-attachments">
              {pendingAttachments.map((attachment) => (
                <span key={attachment.path} className="composer-attachment">
                  <FileText size={14} aria-hidden="true" />
                  <span>{attachment.name}</span>
                  <small>{attachmentDetail(attachment)}</small>
                  <IconButton
                    type="button"
                    size="sm"
                    aria-label={`${t("delete")} ${attachment.name}`}
                    onClick={() => onRemoveAttachment(attachment.path)}
                  >
                    <X size={13} aria-hidden="true" />
                  </IconButton>
                </span>
              ))}
            </div>
          ) : null}
          <form
            className="codex-composer-form"
            onSubmit={onSubmit}
            onDragOver={(event) => event.preventDefault()}
            onDrop={handleDrop}
          >
            <IconButton
              type="button"
              size="md"
              className="codex-attach-btn"
              aria-label={t("addAttachment")}
              title={t("addAttachment")}
              disabled={busy}
              onClick={onAttachFiles}
            >
              <Paperclip size={17} aria-hidden="true" />
            </IconButton>
            <Textarea
              ref={composerRef}
              aria-label={t("askOpenD")}
              value={composerValue}
              rows={1}
              placeholder={t("askOpenD")}
              onChange={(event) => onComposerChange(event.target.value)}
              onKeyDown={handleKeyDown}
            />
            <IconButton
              type="submit"
              size="md"
              className="codex-send-btn"
              aria-label={t("send")}
              disabled={busy || !canSubmit}
            >
              <Send size={17} aria-hidden="true" />
              <span className="sr-only">{t("send")}</span>
            </IconButton>
          </form>
        </div>
      </div>
    </div>
  );
}

function attachmentDetail(attachment: PendingAttachment) {
  const parts = [];
  if (attachment.mime_type) parts.push(attachment.mime_type);
  if (typeof attachment.size === "number") parts.push(formatBytes(attachment.size));
  return parts.join(" - ") || t("pending");
}

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function runOverviewDetail(runView: AgentRunView, plan?: TaskPlan) {
  if (runView.phase?.detail) return runView.phase.detail;
  if (plan?.goal) return plan.goal;
  switch (runView.status) {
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

function runSummaryTitle(
  runView: AgentRunView,
  plan: TaskPlan | undefined,
  fallbackTitle: string,
) {
  if (runView.phase?.label) return runView.phase.label;
  if (runView.status === "complete") return runView.title || t("agentComplete");
  if (runView.status === "failed") return runView.title || t("agentNeedsAttention");
  if (runView.status === "cancelled") return runView.title || t("agentStopped");
  if (plan?.goal) return plan.goal;
  return runView.title || fallbackTitle;
}

function runSummaryEyebrow(runView: AgentRunView) {
  switch (runView.status) {
    case "complete":
      return t("agentComplete");
    case "failed":
      return t("agentNeedsAttention");
    case "cancelled":
      return t("agentStopped");
    case "blocked":
      return t("activityWaitingPermission");
    case "planning":
    case "running":
      return t("agentWorking");
    default:
      return t("agentReady");
  }
}

function runSummaryStatusLabel(runView: AgentRunView) {
  switch (runView.status) {
    case "complete":
      return t("done");
    case "failed":
      return t("failed");
    case "cancelled":
      return t("agentStopped");
    case "blocked":
      return t("blocked");
    case "planning":
    case "running":
      return t("running");
    default:
      return t("idle");
  }
}

function agentActivityCopy(runView: AgentRunView) {
  if (runView.phase?.label) {
    return { title: runView.phase.label };
  }
  switch (runView.status) {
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

function ErrorDiagnosticView({ diagnostic }: { diagnostic: ErrorDiagnostic }) {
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

function RunLiveCard({ run }: { run: LiveRunView }) {
  return (
    <article
      className={`content-card content-card-assistant content-card-running ${run.active ? "is-active" : ""}`}
    >
      <div className="content-card-header">
        <div
          className={`content-card-agent-avatar ${run.active ? "is-breathing" : ""}`}
          aria-hidden="true"
        >
          D
        </div>
        <span className="content-card-agent-name">DoWill</span>
      </div>
      <div className="content-card-body">
        <RunLiveInline run={run} />
      </div>
    </article>
  );
}

function lastAssistantMessageIndexAfterLatestUser(messages: SessionMessage[]) {
  let latestUserIndex = -1;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    if (messages[index].role === "user") {
      latestUserIndex = index;
      break;
    }
  }
  for (let index = messages.length - 1; index > latestUserIndex; index -= 1) {
    if (messages[index].role === "assistant") return index;
  }
  return -1;
}

function RunLiveInline({ run, authorizationLevel }: { run: LiveRunView; authorizationLevel?: AuthorizationLevel }) {
  const visibleActivities = run.activities
    .filter((item) => item.visibility !== "debug")
    .filter((item) => !(authorizationLevel === "full" && item.kind === "permission"))
    .slice()
    .reverse();
  const detailActivities = visibleActivities.filter((a) => isVisibleOperationalActivity(a, authorizationLevel));
  const showDetailsOpen = run.terminalStatus === "failed" || run.terminalStatus === "cancelled";
  const activeTitle = runLiveActiveTitle(run, visibleActivities);
  const displayText = runLiveDisplayText(run, visibleActivities);
  return (
    <div className={`running-progress-inline ${run.active ? "is-active" : ""}`}>
      {detailActivities.length > 0 ? (
        <details
          className="run-live-summary run-live-main-summary"
          {...(showDetailsOpen ? { open: true } : {})}
        >
          <summary className="running-progress-main">
            <span className="running-progress-copy">
              <span className="running-progress-title">{activeTitle}</span>
              {displayText ? (
                <span className="running-progress-detail">{displayText}</span>
              ) : null}
            </span>
          </summary>
          <RunActivityList activities={detailActivities} />
        </details>
      ) : (
        <div className="running-progress-main running-progress-main-streaming">
          <span className="running-progress-copy">
            <span className="running-progress-title">{activeTitle}</span>
            {displayText ? (
              <span className="running-progress-detail">
                <StreamingText text={displayText} />
              </span>
            ) : null}
          </span>
        </div>
      )}
    </div>
  );
}

function runLiveActiveTitle(run: LiveRunView, activities: LiveRunActivity[]) {
  const terminal = primaryLiveActivity(activities) ?? activities[0];
  if (run.terminalStatus === "failed") {
    return terminal?.title?.trim()
      ? `${t("agentNeedsAttention")} - ${terminal.title.trim()}`
      : t("agentNeedsAttention");
  }
  if (run.terminalStatus === "cancelled") {
    return terminal?.title?.trim()
      ? `${t("agentStopped")} - ${terminal.title.trim()}`
      : t("agentStopped");
  }
  if (run.terminalStatus === "blocked") {
    return terminal?.title?.trim()
      ? `${t("agentWaitingPermission")} - ${terminal.title.trim()}`
      : t("agentWaitingPermission");
  }
  const current = primaryLiveActivity(activities.filter(isOperationalLiveActivity));
  if (current?.title?.trim()) {
    return `${t("agentWorking")} - ${current.title.trim()}`;
  }
  const summary = specificRunText(run.summary);
  if (summary) {
    return `${t("agentWorking")} - ${summary}`;
  }
  return run.active ? t("agentWorking") : t("runComplete");
}

function runLiveDisplayText(run: LiveRunView, activities: LiveRunActivity[]) {
  const countText = liveActivityCountText(activities);
  const current =
    run.terminalStatus === "failed" ||
    run.terminalStatus === "cancelled" ||
    run.terminalStatus === "blocked"
      ? activities.find(
          (activity) =>
            activity.status === run.terminalStatus || activity.status === "failed" || activity.status === "cancelled",
        ) ?? primaryLiveActivity(activities)
      : primaryLiveActivity(activities.filter(isOperationalLiveActivity));
  const detail = current?.target?.trim() || current?.detail?.trim();
  if (detail) {
    return [detail, countText].filter(Boolean).join(" - ");
  }
  const hasOperationalActivity = activities.some(
    (activity) =>
      activity.kind !== "request" &&
      activity.kind !== "thinking" &&
      activity.kind !== "final_response",
  );
  const draft = run.assistantDraft.trim();
  if (draft && !hasOperationalActivity) {
    return draft;
  }
  const summary = specificRunText(run.summary);
  if (summary) {
    return summary;
  }
  return countText || (run.active ? "" : t("runComplete"));
}

function primaryLiveActivity(activities: LiveRunActivity[]) {
  const newestFirst = activities.slice();
  const terminal = newestFirst.find(
    (activity) =>
      activity.status === "failed" ||
      activity.status === "cancelled" ||
      activity.status === "blocked",
  );
  if (terminal) return terminal;

  const operational = newestFirst.filter(isOperationalLiveActivity);
  return (
    operational.find((activity) => activity.status === "running" || activity.status === "queued") ??
    operational[0] ??
    newestFirst.find((activity) => activity.status === "running" || activity.status === "queued") ??
    newestFirst[0]
  );
}

function isOperationalLiveActivity(activity: LiveRunActivity) {
  return (
    activity.kind !== "request" &&
    activity.kind !== "thinking" &&
    activity.kind !== "final_response"
  );
}

function isVisibleOperationalActivity(activity: LiveRunActivity, authorizationLevel?: AuthorizationLevel) {
  if (activity.kind === "permission" && authorizationLevel === "full") return false;
  return (
    isOperationalLiveActivity(activity) ||
    activity.status === "failed" ||
    activity.status === "cancelled" ||
    activity.status === "blocked"
  );
}

function liveActivityCountText(activities: LiveRunActivity[]) {
  const operational = activities.filter(isOperationalLiveActivity);
  const completed = operational.filter((activity) => activity.status === "succeeded").length;
  const count = completed > 0 ? completed : operational.length;
  return count > 0 ? `${count} ${t("actions")}` : "";
}

function specificRunText(value?: string) {
  const trimmed = value?.trim() ?? "";
  if (!trimmed) return "";
  const generic = new Set([
    t("agentWorking"),
    t("agentSubmitted"),
    t("activityRequestAccepted"),
    t("runComplete"),
  ]);
  return generic.has(trimmed) ? "" : trimmed;
}

function RunActivityList({ activities }: { activities: LiveRunActivity[] }) {
  return (
    <div
      className="running-operation-list"
      aria-label={t("activityTimeline")}
    >
      {activities.map((item, index) => (
        <div
          key={`${item.id}-${index}`}
          className={`running-operation-row ${item.status} ${item.status === "succeeded" ? "done" : ""}`}
        >
          <span
            className="running-operation-dot"
            data-kind={item.kind}
            aria-hidden="true"
          />
          <span className="running-operation-text">
            <strong>{item.title}</strong>
            {item.target || item.detail ? (
              <small>{item.target || item.detail}</small>
            ) : null}
          </span>
          <span className={`running-operation-badge ${item.status}`}>
            {operationStatusLabel(item.status)}
          </span>
        </div>
      ))}
    </div>
  );
}

function operationStatusLabel(status: LiveRunActivity["status"]) {
  if (status === "running") return t("running");
  if (status === "succeeded") return t("done");
  if (status === "failed") return t("failed");
  if (status === "blocked") return t("blocked");
  if (status === "queued") return t("pending");
  if (status === "cancelled") return t("agentStopped");
  return "";
}

function safeRuntimeEventDetail(event: { payload: Record<string, unknown>; type: string }) {
  if (event.type === "done" || event.type === "assistant_message_completed") {
    return event.type === "done" ? t("runComplete") : t("activityFinalResponseReady");
  }
  const payload = event.payload;
  const detail = [
    stringValue(payload, "summary"),
    stringValue(payload, "error"),
    stringValue(payload, "message.content"),
    stringValue(payload, "result.error"),
    stringValue(payload, "result.command.exit_code"),
  ].filter(Boolean).join(" - ");
  return detail || event.type;
}

function stringValue(payload: Record<string, unknown>, path: string) {
  const value = path.split(".").reduce<unknown>((current, key) => {
    if (typeof current === "object" && current !== null && key in current) {
      return (current as Record<string, unknown>)[key];
    }
    return undefined;
  }, payload);
  if (typeof value === "string") return value;
  if (typeof value === "number") return String(value);
  return "";
}

function debugItemDetail(item: RunTimelineItem) {
  return [
    item.type,
    item.command,
    item.status,
    item.exit_code !== undefined ? `exit ${item.exit_code}` : "",
    item.detail,
  ]
    .filter(Boolean)
    .join(" - ");
}
