import type React from "react";
import { Fragment, useMemo, useState } from "react";
import { t } from "../../i18n";
import { AgentAvatar, ChatMessage } from "./ChatMessage";
import { ChatComposer } from "./ChatComposer";
import { PlanApprovalCard } from "./PlanApprovalCard";
import { PlanProgressPanel } from "./PlanProgressPanel";
import { RuntimeDocumentPanel } from "./RuntimeDocumentPanel";
import { RunLiveCard, RunStreamingAnswer } from "./RunLiveCard";
import {
  RunSummaryDetails,
  type RuntimeHeaderTab,
} from "./RunSummaryDetails";
import { StreamingText } from "./StreamingText";
import { ThreadStatus } from "./ThreadStatus";
import { RunTraceInline } from "../../features/chat-runtime";
import { planCardCanSubmitClarification } from "../../planCardState";
import type {
  RuntimeRunDiagnostics,
  RunPlanViewState,
  RunSummaryViewState,
  RunTranscriptView,
  RunTraceMessageViewState,
  RunTraceViewEntry,
  RunTraceView,
} from "../../features/chat-runtime";
import type {
  AgentRunView,
  InspectorTab,
  PlanActionRef,
  PlanCardView,
  PlanClarificationResponseItem,
  PendingAttachment,
  RunTimelineItem,
  SessionMessage,
  TaskPlan,
  UserActivityView,
} from "../../types";

const PLAN_PROGRESS_COLLAPSED_KEY = "opend.planProgress.collapsed";
const emptyPlanCardsByUserIndex = new Map<number, PlanCardView[]>();
const emptyRunTraceMessageViewState: RunTraceMessageViewState = {
  traceBindings: new Map(),
  currentRunTraceBound: false,
  showLiveRunCard: false,
  showStandaloneRunningProgress: false,
  showSeparateStreamingAnswer: false,
};

function readPlanProgressCollapsed() {
  if (typeof window === "undefined") return false;
  return window.localStorage.getItem(PLAN_PROGRESS_COLLAPSED_KEY) === "true";
}

function writePlanProgressCollapsed(collapsed: boolean) {
  if (typeof window === "undefined") return;
  window.localStorage.setItem(
    PLAN_PROGRESS_COLLAPSED_KEY,
    collapsed ? "true" : "false",
  );
}

export function OverviewView({
  messages,
  runView,
  plan,
  planCards = [],
  planCardsByUserIndex = emptyPlanCardsByUserIndex,
  runPlanViewState: projectedRunPlanViewState,
  runSummaryViewState: projectedRunSummaryViewState,
  verification,
  timelineItems,
  userActivityView,
  runTraceView,
  runTraceMessageViewState = emptyRunTraceMessageViewState,
  runTranscriptView,
  progressStreamingText = "",
  answerStreamingText = "",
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
  onApprovePlan,
  onPlanClarification,
  onRetryFailedStep,
  composerRef,
  draftTask,
  chatScrollRef,
  onChatScroll,
  runtimeDiagnostics,
  activeInspectorTab,
  onInspectorTabChange,
  filesPanel,
  changesPanel,
  terminalPanel,
  onRunTracePermissionAction,
}: {
  messages: SessionMessage[];
  runView: AgentRunView;
  plan?: TaskPlan;
  planCards?: PlanCardView[];
  planCardsByUserIndex?: Map<number, PlanCardView[]>;
  runPlanViewState?: RunPlanViewState;
  runSummaryViewState?: RunSummaryViewState;
  verification: AgentRunView["verification"];
  timelineItems: RunTimelineItem[];
  userActivityView: UserActivityView;
  runTraceView: RunTraceView;
  runTraceViews: RunTraceViewEntry[];
  runTranscriptView?: RunTranscriptView;
  runTraceMessageViewState?: RunTraceMessageViewState;
  progressStreamingText?: string;
  answerStreamingText?: string;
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
  onApprovePlan?: (planRef: PlanActionRef) => void;
  onPlanClarification?: (
    planRef: PlanActionRef,
    response: string,
    responses?: PlanClarificationResponseItem[],
    options?: { allowEmpty?: boolean },
  ) => void | Promise<void>;
  onRetryFailedStep?: (planRef: PlanActionRef, stepId: string) => void;
  composerRef: React.RefObject<HTMLTextAreaElement | null>;
  draftTask: boolean;
  chatScrollRef: React.RefObject<HTMLDivElement | null>;
  onChatScroll: (event: React.UIEvent<HTMLDivElement>) => void;
  streamingText?: string;
  runtimeDiagnostics?: RuntimeRunDiagnostics;
  activeInspectorTab?: InspectorTab;
  onInspectorTabChange?: (tab: RuntimeHeaderTab | "plan") => void;
  filesPanel?: React.ReactNode;
  changesPanel?: React.ReactNode;
  terminalPanel?: React.ReactNode;
  onRunTracePermissionAction?: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
}) {
  const runSummary =
    projectedRunSummaryViewState ?? fallbackRunSummaryViewState(runView);
  const traceBindings = runTraceMessageViewState.traceBindings;
  const showSeparateStreamingAnswer =
    runTraceMessageViewState.showSeparateStreamingAnswer;
  const messageKeys = useMemo(() => stableMessageKeys(messages), [messages]);
  const headerInspectorTab = normalizeHeaderTab(activeInspectorTab);
  const runPlanViewState: RunPlanViewState = projectedRunPlanViewState ?? {
    runStatus: runView.status,
    progressPanelVisible: false,
  };
  const clarificationInputActive = planCardCanSubmitClarification(
    runPlanViewState.actionablePlanCard,
  );
  const progressPlanCard =
    runTranscriptView?.progressPlanCard ?? runPlanViewState.progressPlanCard;
  const progressPlanIsActionable = Boolean(
    progressPlanCard?.actionable &&
      runTranscriptView?.actionablePlanCard?.key === progressPlanCard.key,
  );
  const progressPlanHasInlineTranscript = Boolean(
    progressPlanCard &&
      planCardHasInlineTranscript(
        progressPlanCard,
        runTraceMessageViewState,
        runTraceView,
      ),
  );
  const showPlanProgressPanel =
    Boolean(runPlanViewState.progressPanelVisible && progressPlanCard) &&
    !progressPlanIsActionable &&
    !progressPlanHasInlineTranscript;
  const [planProgressCollapsed, setPlanProgressCollapsed] = useState(
    readPlanProgressCollapsed,
  );
  const showStandaloneProgressCard =
    runTraceMessageViewState.showStandaloneRunningProgress;

  function togglePlanProgressCollapsed() {
    setPlanProgressCollapsed((current) => {
      const next = !current;
      writePlanProgressCollapsed(next);
      return next;
    });
  }

  return (
    <div className="codex-chat overview-shell">
      <RunSummaryDetails
        runView={runView}
        runSummary={runSummary}
        runInProgress={runInProgress}
        verification={verification}
        plan={plan}
        userActivityView={userActivityView}
        timelineItems={timelineItems}
        runtimeDiagnostics={runtimeDiagnostics}
        headerInspectorTab={headerInspectorTab}
        onInspectorTabChange={onInspectorTabChange}
      />

      <RuntimeDocumentPanel
        tab={headerInspectorTab}
        filesPanel={filesPanel}
        changesPanel={changesPanel}
        terminalPanel={terminalPanel}
        onClose={() => onInspectorTabChange?.("plan")}
      />

      {showPlanProgressPanel && progressPlanCard ? (
        <PlanProgressPanel
          planCard={progressPlanCard}
          collapsed={planProgressCollapsed}
          onToggleCollapsed={togglePlanProgressCollapsed}
          busy={busy}
          runInProgress={runInProgress}
          onApprovePlan={onApprovePlan}
        />
      ) : null}

      <div className="codex-chat-messages">
        {messages.length === 0 ? (
          <div
            className="msg-bookmarks-content msg-bookmarks-content-empty"
            ref={chatScrollRef}
            onScroll={onChatScroll}
          >
            <div className="msg-thread-content">
              <ThreadStatus
                error={error}
                errorDiagnostic={errorDiagnostic}
                runView={runView}
              />
              {planCards.map((planCard) => (
                <PlanApprovalCard
                  key={planCard.key}
                  planCard={planCard}
                  busy={busy}
                  runInProgress={runInProgress}
                  onApprovePlan={onApprovePlan}
                  onPlanClarification={onPlanClarification}
                  onRetryFailedStep={onRetryFailedStep}
                />
              ))}
              <div className="codex-chat-empty">
                <strong>{t("newTask")}</strong>
              </div>
              {showStandaloneProgressCard && (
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
            <div
              className="msg-bookmarks-content"
              ref={chatScrollRef}
              onScroll={onChatScroll}
            >
              <div className="msg-thread-content">
                <ThreadStatus
                  error={error}
                  errorDiagnostic={errorDiagnostic}
                  runView={runView}
                />
                {messages.map((message, index) => {
                  const boundTrace = traceBindings.get(index);
                  const boundPlanCards = planCardsByUserIndex.get(index) ?? [];
                  const isCurrentRunTrace =
                    Boolean(boundTrace) &&
                    boundTrace?.runId === runTraceView.runId;
                  const trace = isCurrentRunTrace ? runTraceView : boundTrace?.trace;
                  const showTraceBeforeMessage = Boolean(trace && shouldShowTraceBeforeMessage(trace));
                  const renderAsTranscript =
                    message.role === "assistant" || showTraceBeforeMessage;
                  return (
                    <Fragment key={messageKeys[index]}>
                      <ChatMessage
                        message={message}
                        messageKey={messageKeys[index]}
                        transcript={renderAsTranscript}
                        beforeContent={
                          showTraceBeforeMessage && trace ? (
                            <RunTraceInline
                              trace={trace}
                              progressStreamingText={
                                isCurrentRunTrace ? progressStreamingText : ""
                              }
                              onPermissionAction={
                                trace.active ? onRunTracePermissionAction : undefined
                              }
                            />
                          ) : null
                        }
                      >
                        {isCurrentRunTrace ? (
                          <RunStreamingAnswer text={answerStreamingText} />
                        ) : null}
                      </ChatMessage>
                      {boundPlanCards.map((planCard) => (
                        <PlanApprovalCard
                          key={planCard.key}
                          planCard={planCard}
                          busy={busy}
                          runInProgress={runInProgress}
                          onApprovePlan={onApprovePlan}
                          onPlanClarification={onPlanClarification}
                          onRetryFailedStep={onRetryFailedStep}
                        />
                      ))}
                    </Fragment>
                  );
                })}
                {showStandaloneProgressCard && (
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
                      <AgentAvatar
                        className="content-card-agent-avatar"
                      />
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

      {!clarificationInputActive ? (
        <ChatComposer
          hasMessageBookmarks={false}
          composerValue={composerValue}
          busy={busy}
          pendingAttachments={pendingAttachments}
          composerRef={composerRef}
          onComposerChange={onComposerChange}
          onSubmit={onSubmit}
          onAttachFiles={onAttachFiles}
          onRemoveAttachment={onRemoveAttachment}
          onDropAttachments={onDropAttachments}
        />
      ) : null}
    </div>
  );
}

function normalizeHeaderTab(tab: InspectorTab | undefined): RuntimeHeaderTab | undefined {
  if (
    tab === "files" ||
    tab === "changes" ||
    tab === "terminal"
  ) {
    return tab;
  }
  return undefined;
}

function shouldShowTraceBeforeMessage(trace: RunTraceView): boolean {
  return (
    trace.active ||
    trace.summary.status !== "done" ||
    trace.steps.length > 0 ||
    trace.permissions.length > 0
  );
}

function planCardHasInlineTranscript(
  planCard: PlanCardView,
  runTraceMessageViewState: RunTraceMessageViewState,
  currentTrace: RunTraceView,
): boolean {
  if (!planCard.runId) return false;
  if (
    runTraceMessageViewState.showStandaloneRunningProgress &&
    currentTrace.runId === planCard.runId
  ) {
    return true;
  }
  for (const trace of runTraceMessageViewState.traceBindings.values()) {
    if (trace.runId === planCard.runId) {
      return true;
    }
  }
  return false;
}

function normalizeTraceInput(value: string): string {
  return value.trim().replace(/\s+/g, " ");
}

function stableMessageKeys(messages: SessionMessage[]): string[] {
  const seen = new Map<string, number>();
  return messages.map((message, index) => {
    const base = [
      message.role,
      message.timestamp,
      message.engine_call_id ?? "",
      normalizeTraceInput(message.content).slice(0, 80),
    ].join(":");
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    return count === 0 ? base : `${base}:${count}:${index}`;
  });
}

function fallbackRunSummaryViewState(
  runView: AgentRunView,
): RunSummaryViewState {
  const statusLabel = fallbackRunSummaryStatusLabel(runView.status);
  return {
    title: runView.title || runView.summary || statusLabel,
    detail: runView.summary || t("noMessages"),
    eyebrow: statusLabel,
    statusLabel,
  };
}

function fallbackRunSummaryStatusLabel(status: AgentRunView["status"]) {
  switch (status) {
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
