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

export function App({ api = defaultApi, listenRuntimeEvent }: AppProps) {
  const {
    state,
    composerValue,
    setComposerValue,
    executionProfile,
    setExecutionProfile,
    permissionDraft,
    authorizationDraft,
    locale,
    draftTask,
    projectSwitcherOpen,
    closeProjectSwitcher,
    settingsPageOpen,
    modelSettings,
    modelSettingsScope,
    modelSettingsResult,
    projectRegistry,
    selectedProjectPath,
    setSelectedProjectPath,
    projectSessionsByPath,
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
    visiblePendingPermission,
    activeProjectPath,
    fileReview,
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
    saveModelSettings,
    testModelSettings,
    sendMessage,
    sendAgentAction,
    chooseAttachments,
    pendingAttachments,
    removePendingAttachment,
    handleDroppedAttachments,
    stopGeneration,
    pauseRun,
    resumeRun,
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

  const workspaceContent = showChat ? null : state.activeInspectorTab ===
    "files" ? (
    <FilesPanel
      projectPath={activeProjectPath}
      onOpenFile={openFile}
      onSaveFile={(path, content, hash) =>
        api.directSaveFile(path, content, hash)
      }
      api={api}
    />
  ) : state.activeInspectorTab === "changes" ? (
    <ChangesPanel
      currentFile={state.currentFile}
      review={fileReview}
      fileItems={changeItems}
      checkpoints={state.checkpoints}
      gitStatus={state.gitStatus}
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
    />
  ) : state.activeInspectorTab === "terminal" ? (
    <TerminalPanel
      currentDirectory={state.currentDirectory}
      gitStatus={state.gitStatus}
      files={state.files}
      runtimeItems={timelineItems}
      activeRun={hasActiveRun}
      errorDiagnostic={state.errorDiagnostic}
      api={api}
    />
  ) : null;

  return (
    <main className="cockpit-shell">
      <CodexSidebar
        app={state.app}
        projects={projectRegistry}
        sessionsByPath={projectSessionsByPath}
        activeProjectPath={selectedProjectPath || activeProjectPath}
        activeSessionId={state.app?.current_session_id}
        sidebarExpanded={sidebarExpanded}
        sidebarWidth={sidebarWidth}
        onToggleProject={toggleSidebarProject}
        onNewSessionForProject={newSessionForProject}
        onResume={resumeSession}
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
          providers={modelSettings?.providers ?? []}
          activeProvider={modelSettings?.active_provider}
          activeModel={modelSettings?.active_model}
          executionProfile={executionProfile}
          busy={interactionBusy}
          hasActiveRun={hasActiveRun}
          onPermissionMode={(mode) => void savePermissionMode(mode)}
          onAuthorizationLevel={(level) => void saveAuthorizationLevel(level)}
          onModelChange={(provider, model) =>
            void switchActiveModel(provider, model)
          }
          onExecutionProfileChange={setExecutionProfile}
          onStop={() => void stopGeneration()}
          onTheme={switchTheme}
          onLocale={switchLocale}
          theme={state.theme}
          locale={locale}
        />
        <nav className="cockpit-tabs" aria-label="Task views">
          {cockpitTabs().map((tab) => (
            <button
              key={tab.tab}
              type="button"
              className={
                state.activeInspectorTab === tab.tab
                  ? "cockpit-tab active"
                  : "cockpit-tab"
              }
              onClick={() => setInspectorTab(tab.tab)}
            >
              {tab.label}
            </button>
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
              composerValue={composerValue}
              busy={interactionBusy}
              error={state.error}
              errorDiagnostic={state.errorDiagnostic}
              onComposerChange={setComposerValue}
              onSubmit={sendMessage}
              onAttachFiles={chooseAttachments}
              pendingAttachments={pendingAttachments}
              onRemoveAttachment={removePendingAttachment}
              onDropAttachments={handleDroppedAttachments}
              onCreatePlan={createPlan}
              onPauseRun={pauseRun}
              onResumeRun={resumeRun}
              composerRef={composerRef}
              draftTask={draftTask}
              chatScrollRef={chatScrollRef}
              onChatScroll={handleChatScroll}
              streamingText={streamingText}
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
          scope={modelSettingsScope}
          result={modelSettingsResult}
          busy={state.busy}
          error={state.error}
          permissionMode={permissionDraft}
          authorizationLevel={authorizationDraft}
          theme={state.theme}
          locale={locale}
          onScope={(scope) => void loadModelSettings(scope)}
          onSave={(input) => void saveModelSettings(input)}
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
