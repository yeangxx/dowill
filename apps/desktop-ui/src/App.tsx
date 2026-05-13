import React from "react";
import { api as defaultApi, type ApiClient } from "./ipc";
import { t } from "./i18n";
import { CodexSidebar as _CodexSidebar } from "./components/sidebar/CodexSidebar";
import { AgentSidebar as _AgentSidebar } from "./components/sidebar/AgentSidebar";
import { ProjectSwitcher } from "./components/sidebar/ProjectSwitcher";
import { TaskTopbar as _TaskTopbar } from "./components/topbar/TaskTopbar";
import { OverviewView } from "./components/chat/OverviewView";
import { ChangesPanel } from "./components/inspector/ChangesPanel";
import { FilesPanel } from "./components/inspector/FilesPanel";
import { PermissionDialog } from "./components/inspector/PermissionDialog";
import { TerminalPanel } from "./components/inspector/TerminalPanel";
import { SettingsDialog } from "./components/settings/SettingsDialog";
import { TabButton } from "./components/ui";
import type { InspectorTab } from "./types";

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

function cockpitTabs(): { label: string; tab: InspectorTab }[] {
  return [
    { label: t("overview"), tab: "plan" },
    { label: t("files"), tab: "files" },
    { label: t("changes"), tab: "changes" },
    { label: t("terminal"), tab: "terminal" },
  ];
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
    createTaskPlan: (goal: string, requestedSessionId?: string) =>
      api.createTaskPlan(goal, requestedSessionId ?? sessionId),
    clearTaskPlan: (requestedSessionId?: string) =>
      api.clearTaskPlan(requestedSessionId ?? sessionId),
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
    visibleTimelineItems,
    visibleUserActivityView,
    visibleRunTraceView,
    visibleRunTraceViews,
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
    timelineItems,
    changeItems,
    activeProjectSessions,
    showChat,
    interactionBusy,
    hasActiveRun,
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
    sendAgentAction,
    chooseAttachments,
    pendingAttachments,
    removePendingAttachment,
    handleDroppedAttachments,
    stopGeneration,
    respondPermission,
    createPlan,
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
  const sessionScopedApi = React.useMemo(
    () =>
      bindSessionApi(
        api,
        state.selectedSessionId ?? state.app?.current_session_id,
      ),
    [api, state.selectedSessionId, state.app?.current_session_id],
  );

  const workspaceContent = showChat ? null : currentInspectorTab ===
    "files" ? (
    <FilesPanel
      projectPath={activeProjectPath}
      onOpenFile={openFile}
      onSaveFile={(path, content, hash) => {
        void sessionScopedApi.directSaveFile(
          path,
          content,
          hash,
        );
      }}
      api={sessionScopedApi}
    />
  ) : currentInspectorTab === "changes" ? (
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
  ) : currentInspectorTab === "terminal" ? (
    <TerminalPanel
      currentDirectory={currentDirectory}
      gitStatus={currentGitStatus}
      files={currentFiles}
      activeRun={hasActiveRun}
      errorDiagnostic={currentErrorDiagnostic}
      api={sessionScopedApi}
    />
  ) : null;

  return (
    <main className="cockpit-shell">
      <CodexSidebar
        app={state.app}
        projects={projectRegistry}
        hiddenProjectKeys={hiddenProjectKeys}
        sessionsByPath={projectSessionsByPath}
        activeProjectPath={selectedProjectPath || activeProjectPath}
        activeSessionId={state.selectedSessionId ?? state.app?.current_session_id}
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

      <section className="cockpit-main" aria-label="Task workspace">
        <TaskTopbar
          app={state.app}
          runView={visibleRunView}
          permissionDraft={permissionDraft}
          authorizationDraft={authorizationDraft}
          providers={workbenchModelSettings?.providers ?? []}
          activeProvider={workbenchModelSettings?.active_provider}
          activeModel={workbenchModelSettings?.active_model}
          busy={interactionBusy}
          hasActiveRun={hasActiveRun}
          onPermissionMode={(mode) => void savePermissionMode(mode)}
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
        <nav className="cockpit-tabs" aria-label="Task views">
          {cockpitTabs().map((tab) => (
            <TabButton
              key={tab.tab}
              active={currentInspectorTab === tab.tab}
              className={
                currentInspectorTab === tab.tab
                  ? "cockpit-tab active"
                  : "cockpit-tab"
              }
              onClick={() => setInspectorTab(tab.tab)}
            >
              {tab.label}
            </TabButton>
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
              userActivityView={visibleUserActivityView}
              runTraceView={visibleRunTraceView}
              runTraceViews={visibleRunTraceViews}
              runInProgress={currentRunInProgress}
              composerValue={composerValue}
              busy={interactionBusy}
              error={currentError}
              errorDiagnostic={currentErrorDiagnostic}
              onComposerChange={setComposerValue}
              onSubmit={sendMessage}
              onAttachFiles={chooseAttachments}
              pendingAttachments={pendingAttachments}
              onRemoveAttachment={removePendingAttachment}
              onDropAttachments={handleDroppedAttachments}
              onCreatePlan={createPlan}
              composerRef={composerRef}
              draftTask={draftTask}
              chatScrollRef={chatScrollRef}
              onChatScroll={handleChatScroll}
              streamingText={streamingText}
              runtimeDiagnostics={visibleRuntimeDiagnostics}
              onRunTracePermissionAction={(requestId, allow, alwaysAllowSession) =>
                void respondPermission(allow, alwaysAllowSession, requestId)
              }
            />
          ) : (
            <div className="cockpit-workspace">{workspaceContent}</div>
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
          onClose={closeProjectSwitcher}
          onOpen={addProject}
          onSelectProject={setSelectedProjectPath}
        />
      </section>

      {settingsPageOpen && (
        <SettingsDialog
          settings={modelSettings}
          builtinTools={builtinToolSettings}
          dynamicTools={dynamicToolSettings}
          capabilityLibrary={capabilityLibrary}
          runCapabilitySummary={runCapabilitySummary}
          scope={modelSettingsScope}
          result={modelSettingsResult}
          testResult={modelSettingsTestResult}
          busy={state.busy}
          error={modelSettingsError || currentError}
          permissionMode={permissionDraft}
          authorizationLevel={authorizationDraft}
          theme={state.theme}
          locale={locale}
          onScope={(scope) => void loadModelSettings(scope)}
          onSave={(input) => void saveSettingsDialog(input)}
          onValidateDynamicTools={validateDynamicToolSettings}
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
      )}

      <AgentSidebar
        app={state.app}
        runView={visibleRunView}
        sessionCount={activeProjectSessions}
        busy={interactionBusy}
        onAction={sendAgentAction}
        onSettings={() => void openSettingsPage()}
      />
    </main>
  );
}
