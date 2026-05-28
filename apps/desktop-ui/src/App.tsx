import React from "react";
import { api as defaultApi, type ApiClient } from "./ipc";
import { CodexSidebar as _CodexSidebar } from "./components/sidebar/CodexSidebar";
import { AgentSidebar as _AgentSidebar } from "./components/sidebar/AgentSidebar";
import { ProjectSwitcher } from "./components/sidebar/ProjectSwitcher";
import { TaskTopbar as _TaskTopbar } from "./components/topbar/TaskTopbar";
import { ChangesPanel } from "./components/inspector/ChangesPanel";
import { FilesPanel } from "./components/inspector/FilesPanel";
import { PermissionDialog } from "./components/inspector/PermissionDialog";
import { TerminalPanel } from "./components/inspector/TerminalPanel";
import { SettingsDialog } from "./components/settings/SettingsDialog";
import {
  RuntimeDocument,
  RuntimeWorkbench,
} from "./features/runtime-workbench";

// Memoize layout shells so streaming text changes (which only affect OverviewView)
// do not cascade re-renders into sidebar, topbar, and inspector panels.
const CodexSidebar = React.memo(_CodexSidebar);
const TaskTopbar = React.memo(_TaskTopbar);
const AgentSidebar = React.memo(_AgentSidebar);
import type { ListenRuntimeEvent } from "./runtimeEvents";
import { useWorkbenchController } from "./useWorkbenchController";

interface AppProps {
  api?: ApiClient;
  listenRuntimeEvent?: ListenRuntimeEvent;
}

function bindSessionApi(
  api: ApiClient,
  sessionId?: string,
): ApiClient {
  return {
    ...api,
    listFiles: (path?: string) => api.listFiles(path, sessionId),
    searchProjectFiles: (query: string) => api.searchProjectFiles(query, sessionId),
    getSessionSnapshot: (requestedSessionId?: string) =>
      api.getSessionSnapshot(requestedSessionId ?? sessionId),
    getSessionHistory: (
      requestedSessionId?: string,
      eventTail?: number,
      includeAllEvents?: boolean,
    ) =>
      api.getSessionHistory(requestedSessionId ?? sessionId, eventTail, includeAllEvents),
    sendMessage: (message: string, attachments = [], requestedSessionId?: string) =>
      api.sendMessage(message, attachments, requestedSessionId ?? sessionId),
    listCapabilities: (requestedSessionId?: string) =>
      api.listCapabilities(requestedSessionId ?? sessionId),
    inspectCapability: (id: string, requestedSessionId?: string) =>
      api.inspectCapability(id, requestedSessionId ?? sessionId),
    validateCapabilities: (requestedSessionId?: string) =>
      api.validateCapabilities(requestedSessionId ?? sessionId),
    promoteCapability: (
      id: string,
      confirm: boolean,
      trusted = false,
      requestedSessionId?: string,
    ) => api.promoteCapability(id, confirm, trusted, requestedSessionId ?? sessionId),
    blockCapability: (id: string, requestedSessionId?: string) =>
      api.blockCapability(id, requestedSessionId ?? sessionId),
    deleteCapabilityDraft: (id: string, requestedSessionId?: string) =>
      api.deleteCapabilityDraft(id, requestedSessionId ?? sessionId),
    getRunCapabilitySummary: (requestedSessionId?: string) =>
      api.getRunCapabilitySummary(requestedSessionId ?? sessionId),
    getRuntimeSurface: (requestedSessionId?: string) =>
      api.getRuntimeSurface(requestedSessionId ?? sessionId),
    getSearchStatus: (requestedSessionId?: string) =>
      api.getSearchStatus(requestedSessionId ?? sessionId),
    readFile: (path: string) => api.readFile(path, sessionId),
    previewMutation: (request) => api.previewMutation(request, sessionId),
    applyMutation: (request) => api.applyMutation(request, sessionId),
    previewDiff: (path: string, content: string) =>
      api.previewDiff(path, content, sessionId),
    saveFile: (path: string, content: string, expectedHash?: string) =>
      api.saveFile(path, content, normalizedExpectedHash(expectedHash), sessionId),
    directSaveFile: (path: string, content: string, expectedHash?: string) =>
      api.directSaveFile(path, content, normalizedExpectedHash(expectedHash), sessionId),
    getTaskPlan: (requestedSessionId?: string) =>
      api.getTaskPlan(requestedSessionId ?? sessionId),
    approveTaskPlan: (requestedSessionId?: string, planId?: string, revision?: number) =>
      api.approveTaskPlan(requestedSessionId ?? sessionId, planId, revision),
    rejectTaskPlan: (requestedSessionId, planId, revision, note) =>
      api.rejectTaskPlan(requestedSessionId ?? sessionId, planId, revision, note),
    submitClarification: (
      requestedSessionId,
      planId,
      revision,
      clarificationId,
      response,
      responses,
    ) =>
      api.submitClarification(
        requestedSessionId ?? sessionId,
        planId,
        revision,
        clarificationId,
        response,
        responses,
      ),
    resumeTaskPlan: (requestedSessionId: string | undefined, planId: string, revision: number) =>
      api.resumeTaskPlan(requestedSessionId ?? sessionId, planId, revision),
    submitTaskRunAction: (requestedSessionId, runId, action) =>
      api.submitTaskRunAction(requestedSessionId ?? sessionId, runId, action),
    cancelTaskRun: (requestedSessionId, runId, planId, revision, reason) =>
      api.cancelTaskRun(requestedSessionId ?? sessionId, runId, planId, revision, reason),
    revertCheckpoint: (id: string, requestedSessionId?: string) =>
      api.revertCheckpoint(id, requestedSessionId ?? sessionId),
    stopGeneration: (requestedSessionId?: string) =>
      api.stopGeneration(requestedSessionId ?? sessionId),
    gitStatus: (requestedSessionId?: string) =>
      api.gitStatus(requestedSessionId ?? sessionId),
    gitDiff: (path?: string, staged = false, requestedSessionId?: string) =>
      api.gitDiff(path, staged, requestedSessionId ?? sessionId),
    gitAdd: (path: string, requestedSessionId?: string) =>
      api.gitAdd(path, requestedSessionId ?? sessionId),
    gitCommit: (message: string, requestedSessionId?: string) =>
      api.gitCommit(message, requestedSessionId ?? sessionId),
    gitRestore: (path: string, staged = false, requestedSessionId?: string) =>
      api.gitRestore(path, staged, requestedSessionId ?? sessionId),
    gitLog: (requestedSessionId?: string) =>
      api.gitLog(requestedSessionId ?? sessionId),
    gitLogEntries: (count?: number, requestedSessionId?: string) =>
      api.gitLogEntries(count, requestedSessionId ?? sessionId),
    gitShowDiff: (hash: string, requestedSessionId?: string) =>
      api.gitShowDiff(hash, requestedSessionId ?? sessionId),
    gitCommitFiles: (hash: string, requestedSessionId?: string) =>
      api.gitCommitFiles(hash, requestedSessionId ?? sessionId),
    gitShowFileDiff: (
      hash: string,
      path: string,
      requestedSessionId?: string,
    ) => api.gitShowFileDiff(hash, path, requestedSessionId ?? sessionId),
    generateCommitMessage: (requestedSessionId?: string) =>
      api.generateCommitMessage(requestedSessionId ?? sessionId),
  };
}

function normalizedExpectedHash(hash?: string) {
  const trimmed = hash?.trim();
  return trimmed ? trimmed : undefined;
}

export function App({ api = defaultApi, listenRuntimeEvent }: AppProps) {
  const {
    state,
    composerValue,
    setComposerValue,
    runModeDraft,
    permissionDraft,
    authorizationDraft,
    locale,
    draftTask,
    projectSwitcherOpen,
    closeProjectSwitcher,
    settingsPageOpen,
    modelSettings,
    builtinToolSettings,
    dynamicToolSettings,
    capabilityLibrary,
    runCapabilitySummary,
    searchStatus,
    workbenchModelSettings,
    modelSettingsScope,
    modelSettingsResult,
    modelSettingsError,
    modelSettingsTestResult,
    projectRegistry,
    selectedProjectPath,
    setSelectedProjectPath,
    hiddenProjectKeys,
    projectSessionsByPath,
    sessionRunStatuses,
    globalPendingPermissions,
    sidebarExpanded,
    streamingText,
    sidebarWidth,
    composerRef,
    chatScrollRef,
    handleChatScroll,
    visibleMessages,
    visibleRunView,
    visiblePlan,
    visiblePlanCards,
    visiblePlanCardsByUserIndex,
    visibleRunPlanViewState,
    visibleRunSummaryViewState,
    visibleTimelineItems,
    visibleUserActivityView,
    visibleRunTraceView,
    visibleRunTraceViews,
    visibleRunTranscriptView,
    visibleRunTraceMessageViewState,
    visibleProgressStreamingText,
    visibleAnswerStreamingText,
    visibleRuntimeDiagnostics,
    currentRunInProgress,
    visiblePendingPermission,
    activeProjectPath,
    fileReview,
    currentInspectorTab,
    currentFiles,
    currentFile,
    currentDirectory,
    currentCheckpoints,
    currentGitStatus,
    currentError,
    currentErrorDiagnostic,
    changeItems,
    activeProjectSessions,
    interactionBusy,
    composerBusy,
    hasActiveRun,
    stopAvailable,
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
    saveRunMode,
    savePermissionMode,
    saveAuthorizationLevel,
    openSettingsPage,
    closeSettingsDialog,
    loadModelSettings,
    saveSettingsDialog,
    validateDynamicToolSettings,
    refreshCapabilityLibrary,
    validateCapabilities,
    promoteCapability,
    blockCapability,
    deleteCapabilityDraft,
    testModelSettings,
    sendMessage,
    chooseAttachments,
    pendingAttachments,
    removePendingAttachment,
    handleDroppedAttachments,
    stopGeneration,
    respondPermission,
    approvePlan,
    sendPlanClarification,
    retryFailedPlanStep,
    restoreCheckpoint,
    gitAdd,
    gitUnstage,
    gitRestore,
    gitCommit,
    gitDiff,
    refreshGitStatus,
    switchTheme,
    switchLocale,
    switchActiveModel,
    addProject,
    setInspectorTab,
  } = useWorkbenchController({ api, listenRuntimeEvent });
  const activeSessionId = state.selectedSessionId ?? state.app?.current_session_id;
  const sessionScopedApi = React.useMemo(
    () =>
      bindSessionApi(
        api,
        activeSessionId,
      ),
    [api, activeSessionId],
  );

  const filesPanel = (
    <FilesPanel
      projectPath={activeProjectPath}
      onOpenFile={openFile}
      onSaveFile={(path, content, hash) => {
        void sessionScopedApi.directSaveFile(path, content, hash);
      }}
      api={sessionScopedApi}
    />
  );
  const changesPanel = (
    <ChangesPanel
      currentFile={currentFile}
      review={fileReview}
      fileItems={changeItems}
      checkpoints={currentCheckpoints}
      gitStatus={currentGitStatus}
      onFileDraft={setFileDraft}
      onPreviewDiff={previewDiff}
      onSaveFile={saveFile}
      onRestoreCheckpoint={restoreCheckpoint}
      onGitAdd={gitAdd}
      onGitUnstage={gitUnstage}
      onGitRestore={gitRestore}
      onGitCommit={gitCommit}
      onGitDiff={gitDiff}
      onRefreshGitStatus={refreshGitStatus}
      api={sessionScopedApi}
    />
  );
  const terminalPanel = (
    <TerminalPanel
      currentDirectory={currentDirectory}
      gitStatus={currentGitStatus}
      files={currentFiles}
      activeRun={hasActiveRun}
      errorDiagnostic={currentErrorDiagnostic}
      api={sessionScopedApi}
    />
  );
  const runtimeInspectorTab =
    currentInspectorTab === "settings" ? "plan" : currentInspectorTab;
  return (
    <RuntimeWorkbench
      sidebar={
        <CodexSidebar
          app={state.app}
          projects={projectRegistry}
          hiddenProjectKeys={hiddenProjectKeys}
          sessionsByPath={projectSessionsByPath}
          activeProjectPath={selectedProjectPath || activeProjectPath}
          activeSessionId={activeSessionId}
          sessionRunStatuses={sessionRunStatuses}
          globalPendingPermissions={globalPendingPermissions}
          sidebarExpanded={sidebarExpanded}
          sidebarWidth={sidebarWidth}
          onToggleProject={toggleSidebarProject}
          onNewSessionForProject={newSessionForProject}
          onResume={resumeSession}
          onRespondPermission={(requestId, allow, alwaysAllowSession) =>
            void respondPermission(allow, alwaysAllowSession, requestId)
          }
          onDeleteSession={deleteSession}
          onRemoveProject={removeProject}
          onOpenFolderPicker={openFolderPicker}
          onSettings={() => void openSettingsPage()}
          onResizeStart={handleSidebarDragStart}
          busy={state.busy}
          draftTask={draftTask}
        />
      }
      topbar={
        <TaskTopbar
          app={state.app}
          runView={visibleRunView}
          runModeDraft={runModeDraft}
          authorizationDraft={authorizationDraft}
          providers={workbenchModelSettings?.providers ?? []}
          activeProvider={workbenchModelSettings?.active_provider}
          activeModel={workbenchModelSettings?.active_model}
          busy={interactionBusy}
          hasActiveRun={stopAvailable}
          onRunMode={(mode) => void saveRunMode(mode)}
          onAuthorizationLevel={(level) => void saveAuthorizationLevel(level)}
          onModelChange={(provider, model) =>
            void switchActiveModel(provider, model)
          }
          onStop={() => void stopGeneration()}
          onTheme={switchTheme}
          onLocale={switchLocale}
          theme={state.theme}
          locale={locale}
        />
      }
      document={
        <RuntimeDocument
          messages={visibleMessages}
          runView={visibleRunView}
          plan={visiblePlan}
          planCards={visiblePlanCards}
          planCardsByUserIndex={visiblePlanCardsByUserIndex}
          runPlanViewState={visibleRunPlanViewState}
          runSummaryViewState={visibleRunSummaryViewState}
          verification={visibleRunView.verification}
          timelineItems={visibleTimelineItems}
          userActivityView={visibleUserActivityView}
          runTraceView={visibleRunTraceView}
          runTraceViews={visibleRunTraceViews}
          runTranscriptView={visibleRunTranscriptView}
          runTraceMessageViewState={visibleRunTraceMessageViewState}
          progressStreamingText={visibleProgressStreamingText}
          answerStreamingText={visibleAnswerStreamingText}
          runInProgress={currentRunInProgress}
          composerValue={composerValue}
          busy={composerBusy}
          error={currentError}
          errorDiagnostic={currentErrorDiagnostic}
          onComposerChange={setComposerValue}
          onSubmit={sendMessage}
          onAttachFiles={chooseAttachments}
          pendingAttachments={pendingAttachments}
          onRemoveAttachment={removePendingAttachment}
          onDropAttachments={handleDroppedAttachments}
          onApprovePlan={approvePlan}
          onPlanClarification={sendPlanClarification}
          onRetryFailedStep={retryFailedPlanStep}
          composerRef={composerRef}
          draftTask={draftTask}
          chatScrollRef={chatScrollRef}
          onChatScroll={handleChatScroll}
          streamingText={streamingText}
          runtimeDiagnostics={visibleRuntimeDiagnostics}
          activeInspectorTab={runtimeInspectorTab}
          onInspectorTabChange={(tab) => setInspectorTab(tab)}
          filesPanel={filesPanel}
          changesPanel={changesPanel}
          terminalPanel={terminalPanel}
          onRunTracePermissionAction={(requestId, allow, alwaysAllowSession) =>
            void respondPermission(allow, alwaysAllowSession, requestId)
          }
        />
      }
      inspector={null}
      actions={
        <AgentSidebar
          app={state.app}
          runView={visibleRunView}
          sessionCount={activeProjectSessions}
          onSettings={() => void openSettingsPage()}
        />
      }
      overlays={
        <>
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
            onClose={closeProjectSwitcher}
            onOpen={addProject}
            onSelectProject={setSelectedProjectPath}
          />
        </>
      }
      settings={
        settingsPageOpen ? (
          <SettingsDialog
            settings={modelSettings}
            builtinTools={builtinToolSettings}
            dynamicTools={dynamicToolSettings}
            capabilityLibrary={capabilityLibrary}
            runCapabilitySummary={runCapabilitySummary}
            searchStatus={searchStatus}
            scope={modelSettingsScope}
            result={modelSettingsResult}
            testResult={modelSettingsTestResult}
            busy={state.busy}
            error={modelSettingsError || currentError}
            permissionMode={permissionDraft}
            authorizationLevel={authorizationDraft}
            theme={state.theme}
            locale={locale}
            activeSessionId={activeSessionId}
            onScope={(scope) => void loadModelSettings(scope)}
            onSave={(input) => void saveSettingsDialog(input)}
            onValidateDynamicTools={validateDynamicToolSettings}
            onCompactSessionEvents={(options) =>
              api.compactSessionEvents(activeSessionId, options)
            }
            onRefreshCapabilities={refreshCapabilityLibrary}
            onValidateCapabilities={validateCapabilities}
            onPromoteCapability={promoteCapability}
            onBlockCapability={blockCapability}
            onDeleteCapabilityDraft={deleteCapabilityDraft}
            onTest={(input) => void testModelSettings(input)}
            onClose={closeSettingsDialog}
            onPermissionModeChange={(mode) => void savePermissionMode(mode)}
            onAuthorizationLevelChange={(level) =>
              void saveAuthorizationLevel(level)
            }
            onThemeChange={switchTheme}
            onLocaleChange={switchLocale}
          />
        ) : null
      }
    />
  );
}
