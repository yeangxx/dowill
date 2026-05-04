import type React from "react";
import { Fragment, useState } from "react";
import { FileText, Send } from "lucide-react";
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
  onCreatePlan,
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
  onCreatePlan: (goal: string) => Promise<void>;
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
      if (composerValue.trim().length > 0 && !busy) {
        event.currentTarget.form?.requestSubmit();
      }
    }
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
  return status === "running" || status === "planning" || status === "blocked";
}
