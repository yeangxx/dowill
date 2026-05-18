import type React from "react";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import {
  ChevronLeft,
  ChevronRight,
  FileText,
  FolderTree,
  GitBranch,
  Paperclip,
  Send,
  Terminal,
  X,
} from "lucide-react";
import { t } from "../../i18n";
import { Panel } from "../common/Panel";
import { TaskProgress } from "../inspector/TaskProgress";
import { Button, IconButton, TabButton, Tabs, Textarea } from "../ui";
import { AgentAvatar, ChatMessage } from "./ChatMessage";
import { MessageBookmarks } from "./MessageBookmarks";
import { StreamingText } from "./StreamingText";
import { RunTraceInline } from "../../features/chat-runtime";
import { api as defaultApi } from "../../ipc";
import { planCardCanSubmitClarification } from "../../planCardState";
import {
  streamingTextLooksLikeFinalAnswer,
  streamingTextLooksLikeRunProgress,
} from "../../streamingText";
import type {
  RuntimeRunDiagnostics,
  RunTraceViewEntry,
  RunTraceView,
} from "../../features/chat-runtime";
import type {
  AgentRunView,
  ArtifactRef,
  ErrorDiagnostic,
  InspectorTab,
  PlanActionRef,
  PlanCardView,
  PlanClarificationResponseItem,
  PendingAttachment,
  RunTimelineItem,
  SessionMessage,
  TaskPlan,
  TaskPlanClarification,
  UserActivityView,
} from "../../types";

const PLAN_PROGRESS_COLLAPSED_KEY = "opend.planProgress.collapsed";
const pendingRunId = "__pending__";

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

type RuntimeHeaderTab = Extract<
  InspectorTab,
  "files" | "changes" | "terminal"
>;

export function OverviewView({
  messages,
  runView,
  plan,
  planCards = [],
  verification,
  timelineItems,
  userActivityView,
  runTraceView,
  runTraceViews,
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
  composerRef,
  draftTask,
  chatScrollRef,
  onChatScroll,
  streamingText,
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
  verification: AgentRunView["verification"];
  timelineItems: RunTimelineItem[];
  userActivityView: UserActivityView;
  runTraceView: RunTraceView;
  runTraceViews: RunTraceViewEntry[];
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
  composerRef: React.RefObject<HTMLTextAreaElement | null>;
  draftTask: boolean;
  chatScrollRef: React.RefObject<HTMLDivElement | null>;
  onChatScroll: (event: React.UIEvent<HTMLDivElement>) => void;
  streamingText: string;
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
  const hasMessageBookmarks = messages.length > 0;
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
  const traceBindings = bindRunTracesToAssistantMessages(messages, runTraceViews);
  const currentRunTraceBound = traceBindingsContainsRun(
    traceBindings,
    runTraceView.runId,
  );
  const currentRunTraceEntry = runTraceViews.find(
    (trace) => trace.runId === runTraceView.runId,
  );
  const showStandaloneRunningProgress =
    showLiveRunCard &&
    !currentRunTraceBound &&
    canRenderRunTraceAsStandalone(
      messages,
      currentRunTraceEntry,
      runTraceView,
      runInProgress,
    );
  const progressStreamingText = runTraceView.active && streamingTextLooksLikeRunProgress(streamingText)
    ? streamingText
    : "";
  const answerStreamingText = streamingTextLooksLikeFinalAnswer(streamingText)
    ? streamingText
    : "";
  const showSeparateStreamingAnswer =
    Boolean(answerStreamingText) && !showLiveRunCard;
  const showRunSummary = true;
  const messageKeys = useMemo(() => stableMessageKeys(messages), [messages]);
  const headerInspectorTab = normalizeHeaderTab(activeInspectorTab);
  const headerInspectorPanel = inlineHeaderPanel(headerInspectorTab, {
    filesPanel,
    changesPanel,
    terminalPanel,
  });
  const headerInspectorTitle = headerInspectorTab
    ? runtimeHeaderTitle(headerInspectorTab)
    : undefined;
  const runPlanViewState = useMemo(
    () =>
      selectRunPlanViewState(
        planCards,
        runView.status,
        runInProgress,
        runTraceView.runId,
      ),
    [planCards, runInProgress, runTraceView.runId, runView.status],
  );
  const clarificationInputActive = planCardCanSubmitClarification(
    runPlanViewState.actionablePlanCard,
  );
  const [planProgressCollapsed, setPlanProgressCollapsed] = useState(
    readPlanProgressCollapsed,
  );
  const planCardsByUserIndex = useMemo(
    () => bindPlanCardsToUserMessages(messages, planCards, runTraceViews),
    [messages, planCards, runTraceViews],
  );
  const showStandaloneProgressCard = showStandaloneRunningProgress;

  function handleKeyDown(event: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      if (canSubmit && !busy && !clarificationInputActive) {
        event.currentTarget.form?.requestSubmit();
      }
    }
  }

  function handleDrop(event: React.DragEvent<HTMLFormElement>) {
    if (event.dataTransfer.files.length === 0) return;
    event.preventDefault();
    onDropAttachments(event.dataTransfer.files);
  }

  function togglePlanProgressCollapsed() {
    setPlanProgressCollapsed((current) => {
      const next = !current;
      writePlanProgressCollapsed(next);
      return next;
    });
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
              <AgentAvatar
                className={`run-summary-avatar ${runInProgress ? "is-breathing" : ""}`}
              />
            </span>
            <span className="run-summary-main">
              <strong>{summaryTitle}</strong>
            </span>
            <RuntimeHeaderTabs
              activeTab={headerInspectorTab}
              onSelect={(tab) => onInspectorTabChange?.(tab)}
            />
            <span className="run-summary-side">
              <span className={`run-summary-status run-summary-status-${runView.status}`}>
                {summaryStatusLabel}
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
                        <ArtifactRefActions refs={item.artifact_refs ?? []} />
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

      {headerInspectorPanel && headerInspectorTitle ? (
        <section
          className={`runtime-document-panel runtime-document-panel-${headerInspectorTab}`}
          aria-label={headerInspectorTitle}
        >
          <div className="runtime-document-panel-header">
            <strong>{headerInspectorTitle}</strong>
            <IconButton
              type="button"
              size="sm"
              aria-label={t("close")}
              onClick={() => onInspectorTabChange?.("plan")}
            >
              <X size={14} aria-hidden="true" />
            </IconButton>
          </div>
          <div className="runtime-document-panel-body">
            {headerInspectorPanel}
          </div>
        </section>
      ) : null}

      {runPlanViewState.progressPanelVisible && runPlanViewState.progressPlanCard ? (
        <PlanProgressPanel
          planCard={runPlanViewState.progressPlanCard}
          collapsed={planProgressCollapsed}
          onToggleCollapsed={togglePlanProgressCollapsed}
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
              {threadStatus}
              {planCards.map((planCard) => (
                <PlanApprovalCard
                  key={planCard.key}
                  planCard={planCard}
                  busy={busy}
                  runInProgress={runInProgress}
                  onApprovePlan={onApprovePlan}
                  onPlanClarification={onPlanClarification}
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
            <MessageBookmarks messages={messages} />
            <div
              className="msg-bookmarks-content"
              ref={chatScrollRef}
              onScroll={onChatScroll}
            >
              <div className="msg-thread-content">
                {threadStatus}
                {messages.map((message, index) => {
                  const boundTrace = traceBindings.get(index);
                  const boundPlanCards = planCardsByUserIndex.get(index) ?? [];
                  const isCurrentRunTrace =
                    Boolean(boundTrace) &&
                    boundTrace?.runId === runTraceView.runId;
                  const trace = isCurrentRunTrace ? runTraceView : boundTrace?.trace;
                  return (
                    <Fragment key={messageKeys[index]}>
                      <ChatMessage
                        message={message}
                        messageKey={messageKeys[index]}
                        headerContent={
                          trace ? (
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
        <div className="codex-composer">
          <div className="codex-composer-layout">
            {hasMessageBookmarks ? (
              <div className="codex-composer-bookmark-spacer" aria-hidden="true" />
            ) : null}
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
      ) : null}
    </div>
  );
}

function RuntimeHeaderTabs({
  activeTab,
  onSelect,
}: {
  activeTab?: RuntimeHeaderTab;
  onSelect: (tab: RuntimeHeaderTab) => void;
}) {
  return (
    <Tabs className="run-summary-tabs" aria-label={t("inspector")}>
      {runtimeHeaderTabs().map((tab) => (
        <TabButton
          key={tab.tab}
          active={activeTab === tab.tab}
          className="run-summary-tab"
          onClick={(event) => {
            event.preventDefault();
            event.stopPropagation();
            onSelect(tab.tab);
          }}
        >
          {tab.icon}
          <span>{tab.label}</span>
        </TabButton>
      ))}
    </Tabs>
  );
}

function runtimeHeaderTabs(): {
  tab: RuntimeHeaderTab;
  label: string;
  icon: React.ReactNode;
}[] {
  return [
    { tab: "files", label: t("files"), icon: <FolderTree size={14} aria-hidden="true" /> },
    { tab: "changes", label: t("changes"), icon: <GitBranch size={14} aria-hidden="true" /> },
    { tab: "terminal", label: t("terminal"), icon: <Terminal size={14} aria-hidden="true" /> },
  ];
}

function inlineHeaderPanel(
  tab: RuntimeHeaderTab | undefined,
  panels: {
    filesPanel?: React.ReactNode;
    changesPanel?: React.ReactNode;
    terminalPanel?: React.ReactNode;
  },
) {
  if (tab === "files") return panels.filesPanel;
  if (tab === "changes") return panels.changesPanel;
  if (tab === "terminal") return panels.terminalPanel;
  return null;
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

function runtimeHeaderTitle(tab: RuntimeHeaderTab) {
  if (tab === "files") return t("files");
  if (tab === "changes") return t("changes");
  return t("terminal");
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
        <AgentAvatar
          className={`content-card-agent-avatar ${trace.active ? "is-breathing" : ""}`}
        />
        <div className="content-card-header-status">
          <RunTraceInline
            trace={trace}
            progressStreamingText={progressStreamingText}
            onPermissionAction={onPermissionAction}
          />
        </div>
      </div>
      <div className="content-card-body">
        <RunStreamingAnswer text={answerStreamingText ?? ""} />
      </div>
    </article>
  );
}

function PlanApprovalCard({
  planCard,
  busy,
  runInProgress,
  onApprovePlan,
  onPlanClarification,
}: {
  planCard: PlanCardView;
  busy: boolean;
  runInProgress: boolean;
  onApprovePlan?: (planRef: PlanActionRef) => void;
  onPlanClarification?: (
    planRef: PlanActionRef,
    response: string,
    responses?: PlanClarificationResponseItem[],
    options?: { allowEmpty?: boolean },
  ) => void | Promise<void>;
}) {
  const clarification = planCard.clarification;
  const canApprove =
    planCard.actionable &&
    Boolean(planCard.actionRef) &&
    planCard.approvalRequired &&
    planCard.status === "awaiting_approval";
  const canClarify =
    planCardCanSubmitClarification(planCard);
  const clarificationActionRef =
    canClarify && clarification?.id
      ? {
          ...planCard.actionRef,
          clarificationId: clarification.id,
        }
      : undefined;
  return (
    <article className="content-card content-card-assistant content-card-plan plan-approval-card">
      <div className="content-card-header">
        <AgentAvatar className="content-card-agent-avatar" />
        <span className="content-card-agent-name">{t("plan")}</span>
      </div>
      <div className="content-card-body">
        <div className="plan-approval-header">
          <span>{planCard.status ?? t("planning")}</span>
          <strong>{planCard.summary ?? planCard.goal}</strong>
        </div>
        <div className="plan-approval-goal">
          <span>{t("planGoal")}</span>
          <strong>{planCard.goal}</strong>
        </div>
        {planCard.steps.length > 0 ? (
          <ol className="plan-approval-steps">
            {planCard.steps.map((step) => (
              <li
                key={step.step_id ?? step.id}
                className={`plan-approval-step ${step.status}`}
              >
                <div className="plan-approval-step-main">
                  <strong>{step.title}</strong>
                  <span>{planStepMeta(step)}</span>
                </div>
                <PlanStepDetailList step={step} />
              </li>
            ))}
          </ol>
        ) : (
          <div className="muted">{t("noPlan")}</div>
        )}
        {planCard.submittedClarification ? (
          <PlanClarificationSubmittedReview
            submitted={planCard.submittedClarification}
          />
        ) : clarification ? (
          <PlanClarificationReview
            key={`${planCard.key}:${clarification.id ?? "clarification"}`}
            clarification={clarification}
            busy={busy}
            runInProgress={runInProgress}
            canClarify={canClarify}
            onSubmit={(response, responses) =>
              clarificationActionRef
                ? onPlanClarification?.(
                    clarificationActionRef,
                    response,
                    responses,
                    { allowEmpty: clarification.submit_mode === "optional" },
                  )
                : undefined
            }
          />
        ) : null}
        {planCard.staleReason ? (
          <p className="plan-progress-stale">{planCard.staleReason}</p>
        ) : null}
        {canApprove ? (
          <div className="inline-plan-actions">
            <Button
              type="button"
              variant="primary"
              disabled={busy || runInProgress}
              onClick={() =>
                planCard.actionRef ? onApprovePlan?.(planCard.actionRef) : undefined
              }
            >
              {t("approvePlan")}
            </Button>
          </div>
        ) : null}
      </div>
    </article>
  );
}

function PlanClarificationReview({
  clarification,
  busy,
  runInProgress,
  canClarify,
  onSubmit,
}: {
  clarification: TaskPlanClarification;
  busy: boolean;
  runInProgress: boolean;
  canClarify: boolean;
  onSubmit: (
    response: string,
    responses: PlanClarificationResponseItem[],
  ) => void | Promise<void>;
}) {
  const items = useMemo(
    () => clarificationItems(clarification),
    [clarification],
  );
  const [activeIndex, setActiveIndex] = useState(0);
  const [responses, setResponses] = useState<Record<string, string>>({});
  const [reviewing, setReviewing] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const activeItem = items[Math.min(activeIndex, Math.max(0, items.length - 1))];
  const activeTextRef = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (canClarify && !submitting && !reviewing && activeItem?.allowFreeText) {
      activeTextRef.current?.focus();
    }
  }, [activeItem, canClarify, reviewing, submitting]);
  if (!activeItem) return null;

  const activeKey = clarificationItemKey(activeItem, activeIndex);
  const activeResponse = responses[activeKey] ?? activeItem.defaultResponse ?? "";
  const canGoBack = activeIndex > 0;
  const canGoForward = activeIndex < items.length - 1;
  const submitMode = clarification.submit_mode ?? "all_required";
  const itemAnswer = (item: ReturnType<typeof clarificationItems>[number], index: number) =>
    (responses[clarificationItemKey(item, index)] ?? item.defaultResponse ?? "").trim();
  const answeredCount = items.filter((item, index) => itemAnswer(item, index)).length;
  const missingRequired = items.some(
    (item, index) => item.required && !itemAnswer(item, index),
  );
  const responseRequirementUnmet =
    submitMode === "all_required"
      ? missingRequired
      : submitMode === "any_one"
        ? answeredCount === 0
        : false;
  const submitDisabled =
    submitting ||
    !canClarify ||
    responseRequirementUnmet;
  const answerSummaries = clarificationAnswerSummaries(items, itemAnswer);

  function updateActiveResponse(value: string) {
    setReviewing(false);
    setResponses((current) => ({
      ...current,
      [activeKey]: value,
    }));
  }

  function editAnswer(index: number) {
    setActiveIndex(index);
    setReviewing(false);
  }

  async function submit() {
    if (submitDisabled) return;
    const responseItems = clarificationResponseItems(items, itemAnswer);
    const response = clarificationResponseText(items, itemAnswer);
    if (response || responseItems.length > 0 || submitMode === "optional") {
      setSubmitting(true);
      try {
        await onSubmit(response, responseItems);
      } finally {
        setSubmitting(false);
      }
    }
  }

  if (reviewing) {
    return (
      <section className="plan-clarification plan-clarification-card">
        <div className="plan-clarification-topline">
          <strong>{t("reviewClarificationAnswers")}</strong>
          <span>
            {answeredCount} / {items.length}
          </span>
        </div>
        <p className="plan-clarification-note">{t("clarificationAnswersReady")}</p>
        <ClarificationAnswerList
          answers={answerSummaries}
          editable
          onEdit={editAnswer}
        />
        <div className="plan-clarification-actions">
          <Button
            type="button"
            variant="secondary"
            disabled={submitting}
            onClick={() => setReviewing(false)}
          >
            <ChevronLeft size={14} aria-hidden="true" />
            {t("previous")}
          </Button>
          <Button
            type="button"
            variant="primary"
            disabled={submitDisabled}
            onClick={() => void submit()}
          >
            {t("submitClarification")}
          </Button>
        </div>
      </section>
    );
  }

  return (
    <section className="plan-clarification plan-clarification-card">
      <div className="plan-clarification-topline">
        <strong>{activeItem.question}</strong>
        <span>
          {activeIndex + 1} / {items.length}
        </span>
      </div>
      {items.length > 1 ? (
        <div className="plan-clarification-progress" aria-label={t("steps")}>
          {items.map((item, index) => {
            const completed = Boolean(itemAnswer(item, index));
            return (
              <IconButton
                key={clarificationItemKey(item, index)}
                type="button"
                size="sm"
                variant="ghost"
                className={`plan-clarification-progress-dot ${index === activeIndex ? "active" : ""} ${completed ? "complete" : ""}`}
                aria-label={`${index + 1}. ${item.question}`}
                aria-current={index === activeIndex ? "step" : undefined}
                onClick={() => {
                  setActiveIndex(index);
                  setReviewing(false);
                }}
                disabled={submitting}
              >
                <span className="plan-clarification-progress-dot-inner" aria-hidden="true" />
              </IconButton>
            );
          })}
        </div>
      ) : null}
      {activeItem.options.length > 0 ? (
        <div className="plan-clarification-options">
          {activeItem.options.map((option) => {
            const selected = activeResponse.trim() === option.response_text.trim();
            return (
              <Button
                key={`${option.label}:${option.response_text}`}
                type="button"
                variant={selected ? "primary" : "secondary"}
                disabled={submitting || !canClarify}
                onClick={() => updateActiveResponse(option.response_text)}
              >
                {option.label}
              </Button>
            );
          })}
        </div>
      ) : null}
      {activeItem.allowFreeText ? (
        <Textarea
          ref={activeTextRef}
          aria-label={activeItem.question}
          value={activeResponse}
          onChange={(event) => updateActiveResponse(event.target.value)}
          rows={3}
          disabled={submitting || !canClarify}
          placeholder={t("clarificationFreeTextPlaceholder")}
        />
      ) : null}
      <div className="plan-clarification-actions">
        <Button
          type="button"
          variant="secondary"
          disabled={!canGoBack || submitting}
          onClick={() => setActiveIndex((current) => Math.max(0, current - 1))}
        >
          <ChevronLeft size={14} aria-hidden="true" />
          {t("previous")}
        </Button>
        {canGoForward ? (
          <Button
            type="button"
            variant="secondary"
            disabled={!canGoForward || submitting}
            onClick={() =>
              setActiveIndex((current) => Math.min(items.length - 1, current + 1))
            }
          >
            {t("next")}
            <ChevronRight size={14} aria-hidden="true" />
          </Button>
        ) : (
          <Button
            type="button"
            variant="primary"
            disabled={submitDisabled}
            onClick={() => (items.length > 1 ? setReviewing(true) : void submit())}
          >
            {items.length > 1 ? t("reviewClarificationAnswers") : t("submitClarification")}
          </Button>
        )}
      </div>
    </section>
  );
}

type ClarificationItemView = ReturnType<typeof clarificationItems>[number];

interface ClarificationAnswerSummary {
  key: string;
  question: string;
  answer: string;
  itemIndex?: number;
}

function PlanClarificationSubmittedReview({
  submitted,
}: {
  submitted: NonNullable<PlanCardView["submittedClarification"]>;
}) {
  const answers = submittedClarificationAnswerSummaries(submitted);
  return (
    <section className="plan-clarification plan-clarification-card plan-clarification-submitted">
      <div className="plan-clarification-topline">
        <strong>{t("submittedClarificationAnswers")}</strong>
        <span>{answers.length}</span>
      </div>
      <p className="plan-clarification-note">{t("clarificationAnswerRecorded")}</p>
      <ClarificationAnswerList answers={answers} />
    </section>
  );
}

function ClarificationAnswerList({
  answers,
  editable = false,
  onEdit,
}: {
  answers: ClarificationAnswerSummary[];
  editable?: boolean;
  onEdit?: (index: number) => void;
}) {
  if (answers.length === 0) {
    return <p className="muted">{t("empty")}</p>;
  }
  return (
    <div className="plan-clarification-answer-list">
      {answers.map((answer, index) => (
        <div key={answer.key} className="plan-clarification-answer">
          <div>
            <strong>{answer.question}</strong>
            <p>{answer.answer}</p>
          </div>
          {editable && answer.itemIndex != null ? (
            <Button
              type="button"
              variant="secondary"
              onClick={() => onEdit?.(answer.itemIndex ?? index)}
            >
              {t("editAnswer")}
            </Button>
          ) : null}
        </div>
      ))}
    </div>
  );
}

function clarificationAnswerSummaries(
  items: ClarificationItemView[],
  itemAnswer: (item: ClarificationItemView, index: number) => string,
): ClarificationAnswerSummary[] {
  return items
    .map((item, index) => ({
      key: clarificationItemKey(item, index),
      question: item.question,
      answer: itemAnswer(item, index),
      itemIndex: index,
    }))
    .filter((item) => item.answer.trim().length > 0);
}

function submittedClarificationAnswerSummaries(
  submitted: NonNullable<PlanCardView["submittedClarification"]>,
): ClarificationAnswerSummary[] {
  const items = submitted.clarification
    ? clarificationItems(submitted.clarification)
    : [];
  const structuredAnswers = (submitted.responses ?? [])
    .map((response, index) => {
      const itemIndex = items.findIndex((item) => item.id === response.item_id);
      const item = itemIndex >= 0 ? items[itemIndex] : undefined;
      const answer = response.response_text.trim();
      return answer
        ? {
            key: response.item_id || `submitted-${index}`,
            question: item?.question ?? response.item_id,
            answer,
            itemIndex: itemIndex >= 0 ? itemIndex : undefined,
          }
        : undefined;
    })
    .filter(Boolean) as ClarificationAnswerSummary[];
  if (structuredAnswers.length > 0) return structuredAnswers;

  const response = submitted.response?.trim();
  if (!response) return [];
  if (items.length === 1) {
    return [
      {
        key: clarificationItemKey(items[0], 0),
        question: items[0].question,
        answer: response,
        itemIndex: 0,
      },
    ];
  }
  return [
    {
      key: submitted.clarificationId ?? "submitted-clarification",
      question: submitted.clarification?.question ?? t("submittedClarificationAnswers"),
      answer: response,
    },
  ];
}

function clarificationResponseItems(
  items: ClarificationItemView[],
  itemAnswer: (item: ClarificationItemView, index: number) => string,
): PlanClarificationResponseItem[] {
  return items
    .filter((item) => item.structured)
    .map((item, index) => {
      const answer = itemAnswer(item, index);
      return answer
        ? {
            item_id: item.id,
            response_text: answer,
          }
        : undefined;
    })
    .filter(Boolean) as PlanClarificationResponseItem[];
}

function clarificationResponseText(
  items: ClarificationItemView[],
  itemAnswer: (item: ClarificationItemView, index: number) => string,
) {
  return items
    .map((item, index) => {
      const answer = itemAnswer(item, index);
      if (!answer) return undefined;
      return items.length === 1
        ? answer
        : `${index + 1}. ${item.question}\n${answer}`;
    })
    .filter(Boolean)
    .join("\n\n");
}

function clarificationItems(clarification: TaskPlanClarification) {
  const hasStructuredItems =
    Array.isArray(clarification.items) && clarification.items.length > 0;
  const items = hasStructuredItems
    ? clarification.items ?? []
    : [
        {
          id: clarification.id,
          question: clarification.question,
          options: clarification.options,
          allow_free_text: clarification.allow_free_text,
        },
      ];
  return items
    .map((item, index) => ({
      id: item.id ?? `${clarification.id ?? "clarification"}-${index}`,
      question: item.question.trim(),
      options: item.options ?? [],
      allowFreeText: item.allow_free_text ?? clarification.allow_free_text ?? true,
      required: item.required ?? true,
      defaultResponse: item.default_response,
      structured: hasStructuredItems,
    }))
    .filter((item) => item.question.length > 0);
}

function clarificationItemKey(
  item: ReturnType<typeof clarificationItems>[number],
  index: number,
) {
  return item.id || `clarification-${index}`;
}

function PlanStepDetailList({ step }: { step: PlanCardView["steps"][number] }) {
  const details = [
    step.target_refs?.length
      ? [t("planStepTarget"), step.target_refs.join(", ")]
      : undefined,
    step.expected_effects?.length
      ? [t("planStepExpected"), step.expected_effects.join("; ")]
      : undefined,
    step.done_when?.length
      ? [t("planStepDoneWhen"), step.done_when.join("; ")]
      : undefined,
    step.allowed_tool_groups?.length
      ? [t("planStepTools"), step.allowed_tool_groups.join(", ")]
      : undefined,
  ].filter(Boolean) as [string, string][];
  if (details.length === 0) return null;
  return (
    <dl className="plan-approval-step-details">
      {details.map(([label, value]) => (
        <Fragment key={label}>
          <dt>{label}</dt>
          <dd>{value}</dd>
        </Fragment>
      ))}
    </dl>
  );
}

function planStepMeta(step: PlanCardView["steps"][number]) {
  return [step.kind, step.risk, step.checkpoint_policy, step.status]
    .filter(Boolean)
    .join(" · ");
}

function PlanProgressPanel({
  planCard,
  collapsed,
  onToggleCollapsed,
}: {
  planCard: PlanCardView;
  collapsed: boolean;
  onToggleCollapsed: () => void;
}) {
  if (collapsed) {
    return (
      <aside
        className="plan-progress-panel plan-progress-panel-collapsed"
        aria-label={t("taskProgress")}
      >
        <IconButton
          type="button"
          size="sm"
          className="plan-progress-toggle"
          aria-label={t("expandPlanProgress")}
          title={t("expandPlanProgress")}
          onClick={onToggleCollapsed}
        >
          <ChevronRight size={14} aria-hidden="true" />
        </IconButton>
        {planCard.steps.length > 0 ? (
          <ol className="plan-progress-rail">
            {planCard.steps.map((step, index) => (
              <li key={step.step_id ?? step.id}>
                <IconButton
                  type="button"
                  size="sm"
                  className={`plan-progress-rail-step ${step.status}`}
                  aria-label={`${index + 1}. ${step.title} (${step.status})`}
                  title={`${index + 1}. ${step.title} (${step.status})`}
                  onClick={onToggleCollapsed}
                >
                  <span className="plan-progress-rail-dot" aria-hidden="true" />
                </IconButton>
              </li>
            ))}
          </ol>
        ) : null}
      </aside>
    );
  }
  return (
    <aside className="plan-progress-panel" aria-label={t("taskProgress")}>
      <div className="plan-progress-header">
        <strong>{t("taskProgress")}</strong>
        <div className="plan-progress-header-actions">
          {planCard.status ? <span>{planCard.status}</span> : null}
          <IconButton
            type="button"
            size="sm"
            className="plan-progress-toggle"
            aria-label={t("collapsePlanProgress")}
            title={t("collapsePlanProgress")}
            onClick={onToggleCollapsed}
          >
            <ChevronLeft size={14} aria-hidden="true" />
          </IconButton>
        </div>
      </div>
      <div className="plan-progress-goal">
        <span>{t("planGoal")}</span>
        <strong>{planCard.goal}</strong>
        {planCard.summary ? <small>{planCard.summary}</small> : null}
      </div>
      {planCard.steps.length > 0 ? (
        <ol className="plan-progress-steps">
          {planCard.steps.map((step) => (
            <li key={step.step_id ?? step.id} className={`plan-progress-step ${step.status}`}>
              <span className="plan-progress-step-dot" aria-hidden="true" />
              <span>{step.title}</span>
            </li>
          ))}
        </ol>
      ) : null}
      {planCard.staleReason ? (
        <p className="plan-progress-stale">{planCard.staleReason}</p>
      ) : null}
    </aside>
  );
}

function selectRunPlanViewState(
  planCards: PlanCardView[],
  runStatus: AgentRunView["status"],
  runInProgress: boolean,
  currentRunId?: string,
): {
  runStatus: AgentRunView["status"];
  planStatus?: PlanCardView["status"];
  currentStepId?: string;
  terminalReason?: string;
  progressPanelVisible: boolean;
  progressPlanCard?: PlanCardView;
  actionablePlanCard?: PlanCardView;
} {
  const actionablePlanCard = selectActionablePlanCard(planCards);
  const progressPlanCard = selectProgressPlanCard(
    planCards,
    currentRunId,
    runInProgress,
  );
  const terminalReason = runIsTerminal(runStatus) ? runStatus : undefined;
  return {
    runStatus,
    planStatus: progressPlanCard?.status,
    currentStepId: progressPlanCard?.steps.find((step) => step.status === "running")?.step_id,
    terminalReason,
    progressPanelVisible:
      Boolean(progressPlanCard) &&
      planCardCanShowFloatingProgress(progressPlanCard, runStatus, runInProgress),
    progressPlanCard,
    actionablePlanCard,
  };
}

function selectActionablePlanCard(planCards: PlanCardView[]): PlanCardView | undefined {
  if (planCards.length === 0) return undefined;
  return [...planCards].reverse().find(
    (card) =>
      card.actionable &&
      (card.status === "awaiting_approval" || Boolean(card.clarification)),
  );
}

function selectProgressPlanCard(
  planCards: PlanCardView[],
  currentRunId?: string,
  runInProgress = false,
): PlanCardView | undefined {
  const candidates = [...planCards]
    .reverse()
    .filter((card) => planStatusKeepsProgressVisible(card.status));
  if (currentRunId) {
    if (currentRunId === pendingRunId) {
      return runInProgress ? undefined : candidates[0];
    }
    const currentRunPlan = candidates.find((card) => card.runId === currentRunId);
    if (runInProgress) return currentRunPlan;
    return currentRunPlan ?? candidates[0];
  }
  if (runInProgress) return undefined;
  return candidates[0];
}

function planStatusKeepsProgressVisible(status: PlanCardView["status"] | undefined) {
  return (
    status === "awaiting_approval" ||
    status === "blocked" ||
    status === "approved" ||
    status === "running"
  );
}

function planCardCanShowFloatingProgress(
  planCard: PlanCardView | undefined,
  runStatus: AgentRunView["status"],
  runInProgress: boolean,
) {
  if (!planCard) return false;
  if (planCard.status !== "running") return true;
  return (
    runInProgress ||
    runStatus === "running" ||
    runStatus === "planning" ||
    runStatus === "blocked"
  );
}

function runIsTerminal(status: AgentRunView["status"]) {
  return status === "complete" || status === "failed" || status === "cancelled";
}

function bindPlanCardsToUserMessages(
  messages: SessionMessage[],
  planCards: PlanCardView[],
  traces: RunTraceViewEntry[],
): Map<number, PlanCardView[]> {
  const bindings = new Map<number, PlanCardView[]>();
  const tracesByRunId = new Map(traces.map((trace) => [trace.runId, trace]));
  for (const planCard of planCards) {
    const index = findUserMessageIndexForPlanCard(
      messages,
      planCard,
      planCard.runId ? tracesByRunId.get(planCard.runId) : undefined,
    );
    if (index < 0) continue;
    const cards = bindings.get(index) ?? [];
    cards.push(planCard);
    bindings.set(index, cards);
  }
  return bindings;
}

function findUserMessageIndexForPlanCard(
  messages: SessionMessage[],
  planCard: PlanCardView,
  trace: RunTraceViewEntry | undefined,
): number {
  const normalizedInput = normalizeTraceInput(trace?.input ?? "");
  const anchorTime = parseTime(
    planCard.runStartedAt ??
      trace?.startedAt ??
      planCard.createdAt ??
      planCard.updatedAt,
  );
  let bestIndex = -1;
  let bestDistance = Number.POSITIVE_INFINITY;
  for (let index = 0; index < messages.length; index += 1) {
    const message = messages[index];
    if (message.role !== "user") continue;
    if (normalizedInput && normalizeTraceInput(message.content) !== normalizedInput) {
      continue;
    }
    const messageTime = parseTime(message.timestamp);
    if (anchorTime !== undefined && messageTime !== undefined) {
      if (messageTime > anchorTime + 30_000) continue;
      const distance = Math.abs(anchorTime - messageTime);
      if (distance < bestDistance) {
        bestDistance = distance;
        bestIndex = index;
      }
      continue;
    }
    bestIndex = index;
  }
  if (bestIndex >= 0) return bestIndex;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    if (messages[index].role === "user") return index;
  }
  return -1;
}

function RunStreamingAnswer({ text }: { text: string }) {
  if (!text) return null;
  return (
    <div className="run-streaming-answer content-card-streaming">
      <StreamingText text={text} />
    </div>
  );
}

function bindRunTracesToAssistantMessages(
  messages: SessionMessage[],
  traces: RunTraceViewEntry[],
): Map<number, RunTraceViewEntry> {
  const bindings = new Map<number, RunTraceViewEntry>();
  const usedAssistantIndexes = new Set<number>();
  const orderedTraces = [...traces].sort(compareRunTraceEntries);

  for (const trace of orderedTraces) {
    const directIndex = findAssistantMessageIndexForTrace(
      messages,
      trace,
      usedAssistantIndexes,
    );
    if (directIndex >= 0) {
      bindings.set(directIndex, trace);
      usedAssistantIndexes.add(directIndex);
      continue;
    }

    const assistantIndex = findAssistantMessageIndexAfterUser(
      messages,
      trace,
      usedAssistantIndexes,
    );
    if (assistantIndex >= 0) {
      bindings.set(assistantIndex, trace);
      usedAssistantIndexes.add(assistantIndex);
    }
  }

  return bindings;
}

function traceBindingsContainsRun(
  bindings: Map<number, RunTraceViewEntry>,
  runId: string,
): boolean {
  for (const trace of bindings.values()) {
    if (trace.runId === runId) {
      return true;
    }
  }
  return false;
}

function canRenderRunTraceAsStandalone(
  messages: SessionMessage[],
  traceEntry: RunTraceViewEntry | undefined,
  trace: RunTraceView,
  runInProgress: boolean,
): boolean {
  if (trace.active || runInProgress) {
    return true;
  }
  if (messages.length === 0) {
    return trace.retained;
  }

  const latestUserIndex = findLatestUserMessageIndex(messages);
  if (latestUserIndex < 0 || hasAssistantMessageAfter(messages, latestUserIndex)) {
    return false;
  }
  if (!traceEntry) {
    return false;
  }
  return traceEntryMatchesUserTurn(traceEntry, messages[latestUserIndex]);
}

function traceEntryMatchesUserTurn(
  trace: RunTraceViewEntry,
  userMessage: SessionMessage,
): boolean {
  const normalizedInput = normalizeTraceInput(trace.input);
  if (normalizedInput) {
    return normalizeTraceInput(userMessage.content) === normalizedInput;
  }

  const userTime = parseTime(userMessage.timestamp);
  const traceStart = parseTime(trace.startedAt ?? trace.lastEventAt);
  if (userTime === undefined || traceStart === undefined) {
    return false;
  }
  return traceStart >= userTime - 30_000;
}

function findLatestUserMessageIndex(messages: SessionMessage[]): number {
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    if (messages[index].role === "user") {
      return index;
    }
  }
  return -1;
}

function hasAssistantMessageAfter(
  messages: SessionMessage[],
  userIndex: number,
): boolean {
  for (let index = userIndex + 1; index < messages.length; index += 1) {
    if (messages[index].role === "assistant") {
      return true;
    }
  }
  return false;
}

function findAssistantMessageIndexAfterUser(
  messages: SessionMessage[],
  trace: RunTraceViewEntry,
  usedAssistantIndexes: Set<number>,
): number {
  const normalizedInput = normalizeTraceInput(trace.input);
  let fallbackAssistantIndex = -1;
  for (let index = 0; index < messages.length; index += 1) {
    const message = messages[index];
    if (message.role !== "user") {
      continue;
    }
    const inputMatches =
      normalizedInput &&
      normalizeTraceInput(message.content) === normalizedInput;
    const nextUserIndex = findNextUserMessageIndex(messages, index + 1);
    const assistantIndex = findAssistantMessageIndex(
      messages,
      index + 1,
      nextUserIndex,
      usedAssistantIndexes,
    );
    if (assistantIndex < 0) {
      continue;
    }
    if (!assistantMessageCanOwnTrace(messages[assistantIndex], trace)) {
      continue;
    }
    if (inputMatches) {
      return assistantIndex;
    }
    if (fallbackAssistantIndex < 0) {
      fallbackAssistantIndex = assistantIndex;
    }
  }
  return normalizedInput ? -1 : fallbackAssistantIndex;
}

function findNextUserMessageIndex(
  messages: SessionMessage[],
  start: number,
): number {
  for (let index = start; index < messages.length; index += 1) {
    if (messages[index].role === "user") {
      return index;
    }
  }
  return messages.length;
}

function findAssistantMessageIndex(
  messages: SessionMessage[],
  start: number,
  end: number,
  usedAssistantIndexes: Set<number>,
): number {
  for (let index = end - 1; index >= start; index -= 1) {
    if (messages[index].role === "assistant" && !usedAssistantIndexes.has(index)) {
      return index;
    }
  }
  return -1;
}

function findAssistantMessageIndexForTrace(
  messages: SessionMessage[],
  trace: RunTraceViewEntry,
  usedAssistantIndexes: Set<number>,
): number {
  const finalText = normalizeTraceInput(trace.finalText);
  if (finalText) {
    for (let index = 0; index < messages.length; index += 1) {
      const message = messages[index];
      if (
        message.role === "assistant" &&
        !usedAssistantIndexes.has(index) &&
        normalizeTraceInput(message.content) === finalText
      ) {
        return index;
      }
    }
  }

  const terminalTime = parseTime(trace.terminalAt ?? trace.lastEventAt);
  if (terminalTime === undefined) {
    return -1;
  }
  let bestIndex = -1;
  let bestDistance = Number.POSITIVE_INFINITY;
  for (let index = 0; index < messages.length; index += 1) {
    const message = messages[index];
    if (message.role !== "assistant" || usedAssistantIndexes.has(index)) {
      continue;
    }
    const messageTime = parseTime(message.timestamp);
    if (messageTime === undefined) {
      continue;
    }
    const distance = Math.abs(messageTime - terminalTime);
    if (distance < bestDistance) {
      bestDistance = distance;
      bestIndex = index;
    }
  }
  return bestDistance <= 30_000 ? bestIndex : -1;
}

function assistantMessageCanOwnTrace(
  assistantMessage: SessionMessage,
  trace: RunTraceViewEntry,
): boolean {
  const traceStart = parseTime(trace.startedAt);
  const assistantTime = parseTime(assistantMessage.timestamp);
  if (traceStart === undefined || assistantTime === undefined) {
    return true;
  }
  return traceStart <= assistantTime + 30_000;
}

function compareRunTraceEntries(
  left: RunTraceViewEntry,
  right: RunTraceViewEntry,
): number {
  const leftTime = parseTime(left.startedAt ?? left.lastEventAt);
  const rightTime = parseTime(right.startedAt ?? right.lastEventAt);
  if (leftTime !== undefined && rightTime !== undefined && leftTime !== rightTime) {
    return leftTime - rightTime;
  }
  if (leftTime !== undefined && rightTime === undefined) return -1;
  if (leftTime === undefined && rightTime !== undefined) return 1;
  return left.firstSequence - right.firstSequence;
}

function parseTime(value: string | undefined): number | undefined {
  if (!value) return undefined;
  const parsed = Date.parse(value);
  return Number.isFinite(parsed) ? parsed : undefined;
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

function safeRuntimeEventDetail(event: { payload: Record<string, unknown>; type: string }) {
  if (event.type === "done" || event.type === "assistant_message_completed") {
    return event.type === "done" ? t("runComplete") : t("activityFinalResponseReady");
  }
  const payload = event.payload;
  const detail = [
    stringValue(payload, "summary"),
    stringValue(payload, "error"),
    stringValue(payload, "message.content"),
    stringValue(payload, "result.error.message"),
    stringValue(payload, "result.exit_code"),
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

function ArtifactRefActions({ refs }: { refs: ArtifactRef[] }) {
  if (refs.length === 0) return null;
  return (
    <div className="artifact-ref-actions">
      {refs.map((reference) => (
        <ArtifactRefLoader key={reference.uri} reference={reference} />
      ))}
    </div>
  );
}

function ArtifactRefLoader({ reference }: { reference: ArtifactRef }) {
  const [state, setState] = useState<{
    status: "idle" | "loading" | "loaded" | "failed";
    text: string;
  }>({ status: "idle", text: "" });

  async function load() {
    if (state.status === "loading") return;
    setState({ status: "loading", text: "" });
    try {
      const read = await defaultApi.readArtifact(
        reference.uri,
        sessionIdFromArtifactUri(reference.uri),
        0,
        1024 * 1024,
      );
      const text = decodeArtifactChunk(read.bytes_base64);
      setState({
        status: "loaded",
        text: read.eof ? text : `${text}\n... truncated ...`,
      });
    } catch {
      setState({ status: "failed", text: t("artifactLoadFailed") });
    }
  }

  return (
    <div className="artifact-ref-loader">
      <Button type="button" variant="secondary" onClick={() => void load()}>
        {state.status === "loading" ? t("loading") : t("loadArtifact")}
      </Button>
      <small>
        {[reference.mime_type, `${reference.size_bytes} bytes`, shortHash(reference.sha256)]
          .filter(Boolean)
          .join(" - ")}
      </small>
      {state.status === "loaded" || state.status === "failed" ? (
        <pre className="artifact-ref-preview">{state.text}</pre>
      ) : null}
    </div>
  );
}

function sessionIdFromArtifactUri(uri: string) {
  const rest = uri.replace(/^opend-artifact:\/\/session\//, "");
  const [sessionId] = rest.split("/");
  return sessionId || undefined;
}

function decodeArtifactChunk(base64: string) {
  const binary = atob(base64);
  const bytes = Uint8Array.from(binary, (char) => char.charCodeAt(0));
  return new TextDecoder().decode(bytes);
}

function shortHash(hash: string) {
  return hash ? hash.slice(0, 12) : "";
}
