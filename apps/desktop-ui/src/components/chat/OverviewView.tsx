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
import { RunTraceInline } from "../../features/chat-runtime";
import {
  streamingTextLooksLikeFinalAnswer,
  streamingTextLooksLikeRunProgress,
} from "../../streamingText";
import type {
  RuntimeRunDiagnostics,
  RunTraceView,
} from "../../features/chat-runtime";
import type {
  AgentRunView,
  ErrorDiagnostic,
  PendingAttachment,
  RunTimelineItem,
  SessionMessage,
  TaskPlan,
  UserActivityView,
} from "../../types";

export function OverviewView({
  messages,
  runView,
  plan,
  verification,
  timelineItems,
  userActivityView,
  runTraceView,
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
  runtimeDiagnostics,
  onRunTracePermissionAction,
}: {
  messages: SessionMessage[];
  runView: AgentRunView;
  plan?: TaskPlan;
  verification: AgentRunView["verification"];
  timelineItems: RunTimelineItem[];
  userActivityView: UserActivityView;
  runTraceView: RunTraceView;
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
  runtimeDiagnostics?: RuntimeRunDiagnostics;
  onRunTracePermissionAction?: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
}) {
  const [goal, setGoal] = useState("");
  const steps = plan?.steps ?? [];
  const overviewDetail = runOverviewDetail(runView, plan);
  const summaryTitle = runSummaryTitle(runView, plan);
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
  const liveRunHasReviewableProgress =
    runTraceView.steps.length > 0 ||
    runTraceView.permissions.length > 0 ||
    Boolean(runTraceView.finalStep) ||
    runTraceView.summary.status === "failed" ||
    runTraceView.summary.status === "cancelled" ||
    runTraceView.summary.status === "blocked";
  const shouldRetainLiveRunCard =
    runTraceView.retained && liveRunHasReviewableProgress;
  const showLiveRunCard =
    (runTraceView.active ||
      shouldRetainLiveRunCard ||
      runTraceView.summary.status === "failed" ||
      runTraceView.summary.status === "cancelled" ||
      runInProgress) &&
    (
      runTraceView.retained ||
      runTraceView.steps.length > 0 ||
      runTraceView.permissions.length > 0 ||
      runInProgress
    );
  const runningProgressMessageIndex = showLiveRunCard
    ? lastAssistantMessageIndexAfterLatestUser(messages)
    : -1;
  const showStandaloneRunningProgress =
    showLiveRunCard && runningProgressMessageIndex < 0;
  const progressStreamingText = streamingTextLooksLikeRunProgress(streamingText)
    ? streamingText
    : "";
  const answerStreamingText = streamingTextLooksLikeFinalAnswer(streamingText)
    ? streamingText
    : "";
  const showSeparateStreamingAnswer =
    Boolean(answerStreamingText) && !showLiveRunCard;
  const showRunSummary =
    messages.length > 0 ||
    showStandaloneRunningProgress ||
    Boolean(error) ||
    runView.status === "idle" ||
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
              <RunDiagnosticsView diagnostics={runtimeDiagnostics} />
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
                <RunLiveCard
                  trace={runTraceView}
                  progressStreamingText={progressStreamingText}
                  answerStreamingText={answerStreamingText}
                  onPermissionAction={onRunTracePermissionAction}
                />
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
                        <>
                          <RunTraceInline
                            trace={runTraceView}
                            progressStreamingText={progressStreamingText}
                            onPermissionAction={onRunTracePermissionAction}
                          />
                          <RunStreamingAnswer text={answerStreamingText} />
                        </>
                      ) : null}
                    </ChatMessage>
                  </Fragment>
                ))}
                {showStandaloneRunningProgress && (
                  <RunLiveCard
                    trace={runTraceView}
                    progressStreamingText={progressStreamingText}
                    answerStreamingText={answerStreamingText}
                    onPermissionAction={onRunTracePermissionAction}
                  />
                )}
                {showSeparateStreamingAnswer && (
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
                      <StreamingText text={answerStreamingText} />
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
) {
  if (runView.status === "complete") return runView.title || t("agentComplete");
  if (runView.status === "failed") return runView.title || t("agentNeedsAttention");
  if (runView.status === "cancelled") return runView.title || t("agentStopped");
  if (plan?.goal) return plan.goal;
  return runView.title || t("agentWorking");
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

function RunDiagnosticsView({
  diagnostics,
}: {
  diagnostics?: RuntimeRunDiagnostics;
}) {
  if (!diagnostics) return null;

  const rows = [
    ["Trace", diagnostics.traceId],
    ["Status", diagnostics.status],
    ["Failure stage", diagnostics.failureStage],
    ["Error code", diagnostics.errorCode],
    ["Error source", diagnostics.errorSource],
    ["Message", diagnostics.errorMessage],
    ["Recoverable", diagnostics.recoverable ? "true" : "false"],
    ["Last tool", runtimeToolDetail(diagnostics.lastTool)],
    ["Permission", runtimePermissionDetail(diagnostics.lastPermission)],
    ["Stage time", runtimeStageDurationDetail(diagnostics)],
  ].filter(([, value]) => value);

  if (rows.length === 0 && diagnostics.recentEvidence.length === 0) {
    return null;
  }

  return (
    <div className="runtime-diagnostics">
      {rows.length > 0 ? (
        <dl className="runtime-diagnostic-grid">
          {rows.map(([label, value]) => (
            <Fragment key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </Fragment>
          ))}
        </dl>
      ) : null}
      {diagnostics.recentEvidence.length > 0 ? (
        <div className="runtime-diagnostic-evidence">
          {diagnostics.recentEvidence.slice(0, 4).map((item) => (
            <div key={item.eventId} className="debug-timeline-row">
              <strong>{item.title}</strong>
              <small>
                {[item.type, item.stage, item.status, item.detail]
                  .filter(Boolean)
                  .join(" - ")}
              </small>
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
}

function runtimeToolDetail(
  tool: RuntimeRunDiagnostics["lastTool"],
): string | undefined {
  if (!tool) return undefined;
  return [
    tool.name,
    tool.status,
    tool.target,
    tool.error,
    tool.durationMs !== undefined ? `${tool.durationMs} ms` : "",
  ]
    .filter(Boolean)
    .join(" - ");
}

function runtimePermissionDetail(
  permission: RuntimeRunDiagnostics["lastPermission"],
): string | undefined {
  if (!permission) return undefined;
  return [
    permission.status,
    permission.action,
    permission.risk,
    permission.policy,
    permission.reason,
    permission.affected,
  ]
    .filter(Boolean)
    .join(" - ");
}

function runtimeStageDurationDetail(
  diagnostics: RuntimeRunDiagnostics,
): string | undefined {
  const latest = diagnostics.stageDurations.at(-1);
  if (!latest) return undefined;
  return [latest.stage, `${latest.durationMs} ms`, latest.status]
    .filter(Boolean)
    .join(" - ");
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

function RunLiveCard({
  trace,
  progressStreamingText,
  answerStreamingText,
  onPermissionAction,
}: {
  trace: RunTraceView;
  progressStreamingText?: string;
  answerStreamingText?: string;
  onPermissionAction?: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
}) {
  return (
    <article
      className={`content-card content-card-assistant content-card-running ${trace.active ? "is-active" : ""}`}
    >
      <div className="content-card-header">
        <div
          className={`content-card-agent-avatar ${trace.active ? "is-breathing" : ""}`}
          aria-hidden="true"
        >
          D
        </div>
        <span className="content-card-agent-name">DoWill</span>
      </div>
      <div className="content-card-body">
        <RunTraceInline
          trace={trace}
          progressStreamingText={progressStreamingText}
          onPermissionAction={onPermissionAction}
        />
        <RunStreamingAnswer text={answerStreamingText ?? ""} />
      </div>
    </article>
  );
}

function RunStreamingAnswer({ text }: { text: string }) {
  if (!text) return null;
  return (
    <div className="run-streaming-answer content-card-streaming">
      <StreamingText text={text} />
    </div>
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
