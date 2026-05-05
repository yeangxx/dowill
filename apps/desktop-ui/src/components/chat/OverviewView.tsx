import type React from "react";
import { Fragment, useState } from "react";
import { FileText, Paperclip, Pause, Play, Send, X } from "lucide-react";
import { t } from "../../i18n";
import { Panel } from "../common/Panel";
import { TaskProgress } from "../inspector/TaskProgress";
import { ChatMessage } from "./ChatMessage";
import { MessageBookmarks } from "./MessageBookmarks";
import { StreamingText } from "./StreamingText";
import { StatusIndicator } from "./StatusIndicator";
import type {
  AgentRunView,
  ErrorDiagnostic,
  PendingAttachment,
  RunTimelineItem,
  SessionMessage,
  TaskPlan,
} from "../../types";

export function OverviewView({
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
  onAttachFiles,
  pendingAttachments,
  onRemoveAttachment,
  onDropAttachments,
  onCreatePlan,
  onPauseRun,
  onResumeRun,
  composerRef,
  draftTask,
  chatScrollRef,
  onChatScroll,
  streamingText,
}: {
  messages: SessionMessage[];
  runView: AgentRunView;
  plan?: TaskPlan;
  verification: AgentRunView["verification"];
  timelineItems: RunTimelineItem[];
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
  onPauseRun: () => Promise<void>;
  onResumeRun: () => Promise<void>;
  composerRef: React.RefObject<HTMLTextAreaElement | null>;
  draftTask: boolean;
  chatScrollRef: React.RefObject<HTMLDivElement | null>;
  onChatScroll: (event: React.UIEvent<HTMLDivElement>) => void;
  streamingText: string;
}) {
  const [goal, setGoal] = useState("");
  const steps = plan?.steps ?? [];
  const activity = agentActivityCopy(runView);
  const overviewDetail = runOverviewDetail(runView, plan);
  const recentTimeline = timelineItems
    .filter((item) => item.kind !== "tool" && item.kind !== "verification")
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
  const currentUserMessageIdx = userMessageIndexes.at(-1) ?? -1;
  const executionRecordByMessageIndex = buildExecutionRecordMap(
    userMessageIndexes,
    timelineItems,
  );
  const canSubmit =
    composerValue.trim().length > 0 || pendingAttachments.length > 0;
  const runPaused = runView.status === "paused";
  const showRunControls = runPaused || isRunInProgress(runView.status);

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
    <div className="codex-chat overview-shell">
      <details className="run-details">
        <summary>
          <span className={`run-status-dot run-status-${runView.status}`} />
          <span className="run-summary-main">
            <strong>{runView.title}</strong>
            <small>{overviewDetail}</small>
          </span>
          <span className="run-summary-meta">
            {steps.length} {t("tasks")} 路 {changedFiles.length} {t("files")}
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
                <strong>{draftTask ? t("newTask") : t("agentReady")}</strong>
                <span>{t("askOpenD")}</span>
                <span className="muted" style={{ fontSize: 12 }}>
                  {activity.title}
                </span>
              </div>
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
                    <ChatMessage message={message} />
                    {(executionRecordByMessageIndex.has(index) ||
                      (index === currentUserMessageIdx &&
                        isRunInProgress(runView.status))) && (
                      <StatusIndicator
                        timelineItems={
                          executionRecordByMessageIndex.get(index) ?? []
                        }
                        className="thread-status-indicator"
                        pending={
                          index === currentUserMessageIdx &&
                          isRunInProgress(runView.status)
                        }
                      />
                    )}
                  </Fragment>
                ))}
                {streamingText && (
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
        {pendingAttachments.length > 0 ? (
          <div className="composer-attachments">
            {pendingAttachments.map((attachment) => (
              <span key={attachment.path} className="composer-attachment">
                <FileText size={14} aria-hidden="true" />
                <span>{attachment.name}</span>
                <small>{attachmentDetail(attachment)}</small>
                <button
                  type="button"
                  aria-label={`${t("delete")} ${attachment.name}`}
                  onClick={() => onRemoveAttachment(attachment.path)}
                >
                  <X size={13} aria-hidden="true" />
                </button>
              </span>
            ))}
          </div>
        ) : null}
        {showRunControls ? (
          <div
            className="composer-run-control"
            role="group"
            aria-label={t("runControl")}
          >
            <button
              type="button"
              className={runPaused ? "active" : ""}
              onClick={() => {
                void (runPaused ? onResumeRun() : onPauseRun());
              }}
            >
              {runPaused ? (
                <Play size={14} aria-hidden="true" />
              ) : (
                <Pause size={14} aria-hidden="true" />
              )}
              <span>{runPaused ? t("resume") : t("pause")}</span>
            </button>
          </div>
        ) : null}
        <form
          className="codex-composer-form"
          onSubmit={onSubmit}
          onDragOver={(event) => event.preventDefault()}
          onDrop={handleDrop}
        >
          <button
            type="button"
            className="codex-attach-btn"
            aria-label={t("addAttachment")}
            title={t("addAttachment")}
            disabled={busy}
            onClick={onAttachFiles}
          >
            <Paperclip size={17} aria-hidden="true" />
          </button>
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
            disabled={busy || !canSubmit}
          >
            <Send size={17} aria-hidden="true" />
            <span className="sr-only">{t("send")}</span>
          </button>
        </form>
      </div>
    </div>
  );
}

function attachmentDetail(attachment: PendingAttachment) {
  const parts = [];
  if (attachment.mime_type) parts.push(attachment.mime_type);
  if (typeof attachment.size === "number") parts.push(formatBytes(attachment.size));
  return parts.join(" · ") || t("pending");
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
    case "paused":
      return t("pause");
    case "complete":
      return t("agentComplete");
    default:
      return t("noMessages");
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
    case "paused":
      return { title: t("pause") };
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

function buildExecutionRecordMap(
  userMessageIndexes: number[],
  timelineItems: RunTimelineItem[],
) {
  const records = new Map<number, RunTimelineItem[]>();
  if (userMessageIndexes.length === 0 || timelineItems.length === 0) {
    return records;
  }

  const groups = groupTimelineItemsByRun(timelineItems);
  const alignedGroups =
    groups.length > userMessageIndexes.length
      ? groups.slice(groups.length - userMessageIndexes.length)
      : groups;
  const firstUserIdx =
    userMessageIndexes.length - alignedGroups.length;

  alignedGroups.forEach((group, offset) => {
    const messageIndex = userMessageIndexes[firstUserIdx + offset];
    if (messageIndex !== undefined) {
      records.set(messageIndex, group);
    }
  });

  return records;
}

function groupTimelineItemsByRun(timelineItems: RunTimelineItem[]) {
  const groups: RunTimelineItem[][] = [];
  for (const item of timelineItems) {
    if (isRunBoundaryItem(item)) {
      groups.push([item]);
      continue;
    }
    if (groups.length === 0) {
      groups.push([]);
    }
    groups[groups.length - 1].push(item);
  }
  return groups.filter((group) => group.length > 0);
}

function isRunBoundaryItem(item: RunTimelineItem) {
  return (
    item.id.includes("run_started") ||
    (item.kind === "runtime" &&
      typeof item.payload.input === "string" &&
      !item.status &&
      !item.command)
  );
}

function isRunInProgress(status: AgentRunView["status"]) {
  return status === "running" || status === "planning" || status === "blocked" || status === "paused";
}
