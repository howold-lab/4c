import { useOverviewStore } from "../../stores/useOverviewStore";
import { OverviewPage } from "../../features/overview/OverviewPage";
import { TaskOverviewPage } from "../../features/overview/TaskOverviewPage";
import { useGroupActivityFeed } from "../../stores/useGroupActivityStore";
import { QuickJump } from "../../features/overview/QuickJump";
import { requestWorkspaceNavigation } from "../../stores/workspaceNavigation";
import { canOpenExistingSessions } from "../../features/connect/existingSessionsAccess";
import { WorkspaceNavigationDialog } from "../workspace/WorkspaceNavigationDialog";
import { useCallback, useEffect, useState, type CSSProperties } from "react";
import { useSidebarSectionsStore } from "../../stores/useSidebarSectionsStore";
import { ErrorBoundary } from "../ErrorBoundary";
import { AppHeader } from "../layout/AppHeader";
import { GroupConnectionsControl } from "../../features/connect/GroupConnectionsControl";
import { useModalStore } from "../../stores/useModalStore";
import { GroupSidebar } from "../layout/GroupSidebar";
import { HostStatusLine } from "../../features/hostStatus/HostStatusLine";
import type { GroupControl } from "../../utils/groupControls";
import { isCodexVoiceMobileDockVisible } from "../../features/codexVoice/codexVoiceAttention";
import {
  CodexVoiceMobileDock,
  CodexVoiceOverlays,
} from "../../features/codexVoice/CodexVoiceShellSurfaces";
import type { CodexVoiceShellState } from "../../features/codexVoice/useCodexVoiceShell";
import { useVoiceViewedMessages } from "../../features/codexVoice/useVoiceViewedMessages";
import { useUIStore } from "../../stores";
import { useUnattendedStore } from "../../stores/useUnattendedStore";
import { PendingInbox } from "../../features/pendingReplies/PendingInbox";
import { useVisiblePendingSummary } from "../../features/pendingReplies/useVisiblePendingSummary";
import { useChatObscuringView } from "../../hooks/useChatObscuringView";
import { ActorTab } from "../../pages/ActorTab";
import { ChatTab } from "../../pages/chat";
import type {
  Actor,
  GroupContext,
  GroupDoc,
  GroupMeta,
  GroupRuntimeStatus,
  TextScale,
} from "../../types";
import {
  getSidebarWidthCssValue,
  SIDEBAR_COLLAPSED_WIDTH,
  groupMessagesVisible,
} from "../../stores/useUIStore";
import type { ComposerMentionKind } from "../../pages/chat/chatMentionSuggestions";
import type { ConnectWorkbench } from "../../features/connect/useConnectWorkbench";
type AppShellProps = {
  codexVoice: CodexVoiceShellState;
  connectEmbedded?: boolean;
  connect?: ConnectWorkbench;
  remoteWorkspace?: React.ReactNode;
  canUseVoice?: boolean;
  onOpenVoiceSource?: (groupId: string, eventId: string) => void;
  /** Opens a message in its Group's conversation, as a notification does. */
  onOpenMessage?: (groupId: string, eventId: string) => void;
  orderedGroups: GroupMeta[];
  archivedGroupIds: string[];
  selectedGroupId: string;
  groupDoc: GroupDoc | null;
  groupContext: GroupContext | null;
  actors: Actor[];
  runtimeActors: Actor[];
  recipientActors: Actor[];
  recipientActorsBusy: boolean;
  destGroupScopeLabel: string;
  activeTab: string;
  busy: string;
  isTransitioning: boolean;
  sidebarOpen: boolean;
  sidebarCollapsed: boolean;
  sidebarWidth: number;
  isDark: boolean;
  isSmallScreen: boolean;
  webReadOnly: boolean;
  selectedGroupRunning: boolean | null;
  selectedGroupRuntimeStatus: GroupRuntimeStatus | null;
  selectedGroupActorsHydrating: boolean;
  selectedGroupActorStatusProvisional: boolean;
  theme: "light" | "dark" | "system";
  textScale: TextScale;
  sseStatus: "connected" | "connecting" | "disconnected";
  groupLabelById: Record<string, string>;
  mentionFilter?: string;
  mentionKind?: ComposerMentionKind;
  mentionActorScope?: "selected" | "destination";
  showMentionMenu: boolean;
  composerRef: React.RefObject<HTMLTextAreaElement | null>;
  fileInputRef: React.RefObject<HTMLInputElement | null>;
  eventContainerRef: React.MutableRefObject<HTMLDivElement | null>;
  contentRef: React.MutableRefObject<HTMLDivElement | null>;
  chatAtBottomRef: React.MutableRefObject<boolean>;
  onThemeChange: (theme: "light" | "dark" | "system") => void;
  onTextScaleChange: (scale: TextScale) => void;
  onSelectGroup: (groupId: string) => void;
  onWarmGroup: (groupId: string) => void;
  onCreateGroup: (() => void) | undefined;
  onCloseSidebar: () => void;
  onToggleSidebar: () => void;
  onResizeSidebar: (width: number) => void;
  onReorderGroupsInSection: (
    section: "working" | "archived",
    fromIndex: number,
    toIndex: number,
  ) => void;
  onArchiveGroup: (groupId: string) => void;
  onRestoreGroup: (groupId: string) => void;
  onControlGroup: (groupId: string, control: GroupControl) => void;
  onDeleteGroup: (groupId: string) => void;
  onOpenSidebar: () => void;
  onOpenGroupEdit: (() => void) | undefined;
  onOpenSearch: () => void;
  searchOpen?: boolean;
  onOpenContext: () => void;
  onStartGroup: () => void;
  onOpenSettings: () => void;
  canAccessAccount: boolean;
  /** This viewer may read the CCCC host: a confirmed administrator of the private Web. */
  hostStatusAllowed: boolean;
  accountLabel?: string | null;
  onOpenAccount: () => void;
  onOpenMobileMenu: () => void;
  onTabChange: (tab: string) => void;
  appendComposerFiles: (files: File[]) => void;
  setMentionFilter: React.Dispatch<React.SetStateAction<string>>;
  setMentionKind: React.Dispatch<React.SetStateAction<ComposerMentionKind>>;
  setMentionActorScope: React.Dispatch<React.SetStateAction<"selected" | "destination">>;
  setMentionTargetGroupId: React.Dispatch<React.SetStateAction<string>>;
  setShowMentionMenu: React.Dispatch<React.SetStateAction<boolean>>;
  getTermEpoch: (actorId: string) => number;
  onToggleActorEnabled: (actor: Actor, isRunning?: boolean) => void;
  onRelaunchActor: (actor: Actor) => void;
  onNewActorSession: (actor: Actor) => void;
  onEditActor: (actor: Actor) => void;
  onRemoveActor: (actor: Actor, activeTab: string) => void;
  onOpenActorInbox: (actor: Actor) => void;
  onRefreshActors: () => void;
  onTouchStart: (event: React.TouchEvent) => void;
  onTouchEnd: (event: React.TouchEvent) => void;
};

export function AppShell({
  codexVoice,
  connectEmbedded = false,
  connect,
  remoteWorkspace,
  canUseVoice = false,
  onOpenVoiceSource,
  onOpenMessage,
  orderedGroups,
  archivedGroupIds,
  selectedGroupId,
  groupDoc,
  groupContext,
  actors,
  runtimeActors,
  recipientActors,
  recipientActorsBusy,
  destGroupScopeLabel,
  activeTab,
  busy,
  isTransitioning,
  sidebarOpen,
  sidebarCollapsed,
  sidebarWidth,
  isDark,
  isSmallScreen,
  webReadOnly,
  selectedGroupRunning,
  selectedGroupRuntimeStatus,
  selectedGroupActorsHydrating,
  selectedGroupActorStatusProvisional,
  theme,
  textScale,
  sseStatus,
  groupLabelById,
  mentionFilter,
  mentionKind,
  mentionActorScope,
  showMentionMenu,
  composerRef,
  fileInputRef,
  eventContainerRef,
  contentRef,
  chatAtBottomRef,
  onThemeChange,
  onTextScaleChange,
  onSelectGroup,
  onWarmGroup,
  onCreateGroup,
  onCloseSidebar,
  onToggleSidebar,
  onResizeSidebar,
  onReorderGroupsInSection,
  onArchiveGroup,
  onRestoreGroup,
  onControlGroup,
  onDeleteGroup,
  onOpenSidebar,
  onOpenGroupEdit,
  onOpenSearch,
  searchOpen,
  onOpenContext,
  onStartGroup,
  onOpenSettings,
  canAccessAccount,
  hostStatusAllowed,
  accountLabel,
  onOpenAccount,
  onOpenMobileMenu,
  onTabChange,
  appendComposerFiles,
  setMentionFilter,
  setMentionKind,
  setMentionActorScope,
  setMentionTargetGroupId,
  setShowMentionMenu,
  getTermEpoch,
  onToggleActorEnabled,
  onRelaunchActor,
  onNewActorSession,
  onEditActor,
  onRemoveActor,
  onOpenActorInbox,
  onRefreshActors,
  onTouchStart,
  onTouchEnd,
}: AppShellProps) {
  const shellStyle = {
    "--sidebar-width": sidebarCollapsed
      ? `${SIDEBAR_COLLAPSED_WIDTH}px`
      : getSidebarWidthCssValue(sidebarWidth),
  } as CSSProperties;
  const setGroupConnections = useModalStore((state) => state.setGroupConnections);
  const openSettingsTarget = useModalStore((state) => state.openSettingsTarget);
  const [workControlsHost, setWorkControlsHost] = useState<HTMLDivElement | null>(null);
  const [sidePanelControlsHost, setSidePanelControlsHost] = useState<HTMLDivElement | null>(null);
  const [mobileReadingHidden, setMobileReadingHidden] = useState(false);
  const [mobileReadingOverlay, setMobileReadingOverlay] = useState(false);
  const mobileUnattended = useUnattendedStore((state) => state.unattended?.enabled === true);
  const messagesVisible = useUIStore((state) => groupMessagesVisible(selectedGroupId, state));
  // The list of every Group's requests takes the workspace's place, like a remote Group, while
  // the Group behind it stays loaded so that returning to it keeps its view.
  const pendingInboxOpen = useUIStore((state) => state.pendingInboxOpen);
  const visiblePending = useVisiblePendingSummary();
  const inboxShown = pendingInboxOpen && !!visiblePending && !remoteWorkspace && !connectEmbedded;
  const overviewOpen =
    useOverviewStore((state) => state.open) && !remoteWorkspace && !connectEmbedded;
  const overviewView = useOverviewStore((state) => state.view);
  const workspaceReplaced = Boolean(remoteWorkspace) || inboxShown || overviewOpen;
  // Messages arriving behind the list are not seen, so they still count as unread.
  useChatObscuringView(inboxShown);
  useEffect(() => {
    // Ends the visit when the list cannot show: a remote Group, no access, indicators off.
    if (pendingInboxOpen && !inboxShown) useUIStore.getState().setPendingInboxOpen(false);
  }, [inboxShown, pendingInboxOpen]);
  const openPendingInbox = useCallback(() => {
    requestWorkspaceNavigation(() => {
      useOverviewStore.getState().hide();
      connect?.selectLocal();
      useUIStore.getState().setPendingInboxOpen(true);
      onCloseSidebar();
    });
  }, [connect, onCloseSidebar]);
  const openGroupFromInbox = useCallback(
    (groupId: string) => requestWorkspaceNavigation(() => onSelectGroup(groupId)),
    [onSelectGroup],
  );
  const openGroupFromOverview = (groupId: string) => {
    useOverviewStore.getState().hide();
    if (groupId === selectedGroupId) onSelectGroup(groupId);
    else requestWorkspaceNavigation(() => onSelectGroup(groupId));
  };
  const openTaskFromOverview = (groupId: string, taskId: string) => {
    useOverviewStore.getState().hide();
    const open = () => useModalStore.getState().openContextTask(taskId);
    if (groupId === selectedGroupId) open();
    else
      requestWorkspaceNavigation(() => {
        onSelectGroup(groupId);
        open();
      });
  };
  const archivedSet = new Set(archivedGroupIds);
  const workingGroups = orderedGroups.filter((group) => !archivedSet.has(group.group_id));
  useGroupActivityFeed(workingGroups, !remoteWorkspace && !connectEmbedded);
  // The sidebar's sections are shared by every device; read them once for this page.
  const sectionsLoaded = useSidebarSectionsStore((state) => state.loaded);
  useEffect(() => {
    if (!sectionsLoaded && !remoteWorkspace && !connectEmbedded)
      void useSidebarSectionsStore.getState().load();
  }, [connectEmbedded, remoteWorkspace, sectionsLoaded]);
  const openPendingReplies = useCallback(
    (groupId: string) => {
      requestWorkspaceNavigation(() => {
        useOverviewStore.getState().hide();
        onSelectGroup(groupId);
        useGroupStore.getState().closeChatWindow(groupId);
        const ui = useUIStore.getState();
        ui.setChatSenderFilter(groupId, []);
        ui.setChatFilter(groupId, "pending_user");
        ui.setGroupWorkView(groupId, "messages");
        ui.setChatMobileSurface(groupId, "messages");
        ui.setActiveTab("chat");
        onCloseSidebar();
      });
    },
    [onSelectGroup, onCloseSidebar],
  );
  const openGroupAutomation = useCallback(
    (groupId: string) => {
      const open = () => {
        onCloseSidebar();
        openSettingsTarget({ scope: "group", tab: "automation" });
      };
      // Group settings follow the selected Group, so select it first.
      if (!workspaceReplaced && groupId === selectedGroupId) open();
      else
        requestWorkspaceNavigation(() => {
          onSelectGroup(groupId);
          open();
        });
    },
    [onCloseSidebar, onSelectGroup, openSettingsTarget, workspaceReplaced, selectedGroupId],
  );
  useVoiceViewedMessages(
    contentRef,
    selectedGroupId,
    !webReadOnly && canUseVoice && messagesVisible && !workspaceReplaced,
  );

  // The host readings sit at the bottom of the sidebar. A phone's sidebar is a drawer that stays
  // mounted when closed, so it reads only while the drawer is open.
  const hostStatusEnabled = hostStatusAllowed && (!isSmallScreen || sidebarOpen);

  return (
    <PendingReplyNavigationContext.Provider value={openPendingReplies}>
      <QuickJump
        groups={orderedGroups}
        enabled={!remoteWorkspace && !connectEmbedded}
        onOpenGroup={openGroupFromOverview}
        onOpenOverview={(view) => useOverviewStore.getState().show(view)}
      />
      <div
        className={`relative h-full min-h-0 ${connectEmbedded ? "" : "md:grid md:[grid-template-columns:var(--sidebar-width)_minmax(0,1fr)]"}`}
        style={shellStyle}
      >
        {!connectEmbedded ? (
          <GroupSidebar
            connect={connect}
            orderedGroups={orderedGroups}
            archivedGroupIds={archivedGroupIds}
            selectedGroupId={workspaceReplaced ? "" : selectedGroupId}
            overviewView={overviewOpen ? overviewView : null}
            onOpenOverview={
              remoteWorkspace || connectEmbedded
                ? undefined
                : (view) => {
                    useUIStore.getState().setPendingInboxOpen(false);
                    useOverviewStore.getState().show(view);
                  }
            }
            isOpen={sidebarOpen}
            isCollapsed={sidebarCollapsed}
            sidebarWidth={sidebarWidth}
            isDark={isDark}
            readOnly={webReadOnly}
            codexVoice={canUseVoice ? codexVoice : undefined}
            footer={<HostStatusLine enabled={hostStatusEnabled} />}
            onSelectGroup={(groupId) => {
              useOverviewStore.getState().hide();
              if (!workspaceReplaced && groupId === selectedGroupId) onSelectGroup(groupId);
              else requestWorkspaceNavigation(() => onSelectGroup(groupId));
            }}
            onWarmGroup={onWarmGroup}
            onCreateGroup={onCreateGroup}
            onClose={onCloseSidebar}
            onToggleCollapse={onToggleSidebar}
            onResizeWidth={onResizeSidebar}
            onReorderSection={onReorderGroupsInSection}
            onArchiveGroup={onArchiveGroup}
            onRestoreGroup={onRestoreGroup}
            onControlGroup={webReadOnly ? undefined : onControlGroup}
            onDeleteGroup={webReadOnly || !canAccessAccount ? undefined : onDeleteGroup}
            onOpenGroupConnections={
              !webReadOnly && canAccessAccount ? setGroupConnections : undefined
            }
            onOpenGroupAutomation={webReadOnly ? undefined : openGroupAutomation}
            pendingInbox={
              onOpenMessage ? { active: inboxShown, onOpen: openPendingInbox } : undefined
            }
          />
        ) : null}

        <main
          data-group-shell
          inert={(!connectEmbedded && isSmallScreen && sidebarOpen) || undefined}
          className="absolute inset-0 flex h-full min-h-0 flex-col overflow-hidden md:relative md:inset-auto bg-transparent md:bg-[var(--color-chat-bg)]"
        >
          {overviewOpen ? (
            <div className="absolute inset-0 z-30 flex min-h-0 flex-col" data-overview-layer>
              <ErrorBoundary>
                {overviewView === "tasks" ? (
                  <TaskOverviewPage
                    groups={workingGroups}
                    readOnly={webReadOnly}
                    onOpenGroup={openGroupFromOverview}
                    onOpenTask={openTaskFromOverview}
                    onOpenSidebar={onOpenSidebar}
                  />
                ) : (
                  <OverviewPage
                    groups={workingGroups}
                    readOnly={webReadOnly}
                    onOpenGroup={openGroupFromOverview}
                    onOpenPending={openPendingReplies}
                    onOpenSidebar={onOpenSidebar}
                    onOpenTasks={() => useOverviewStore.getState().show("tasks")}
                  />
                )}
              </ErrorBoundary>
            </div>
          ) : null}
          {remoteWorkspace ||
            (inboxShown && onOpenMessage ? (
              <PendingInbox
                orderedGroups={orderedGroups}
                archivedGroupIds={archivedGroupIds}
                isDark={isDark}
                groupLabelById={groupLabelById}
                onOpenSidebar={onOpenSidebar}
                onOpenGroup={openGroupFromInbox}
                onOpenMessage={onOpenMessage}
              />
            ) : (
            <>
              <AppHeader
                mobileReadingHidden={isSmallScreen && mobileReadingHidden}
                mobileReadingOverlay={isSmallScreen && mobileReadingOverlay}
                workControlsRef={setWorkControlsHost}
                sidePanelControlsRef={setSidePanelControlsHost}
                theme={theme}
                textScale={textScale}
                onThemeChange={onThemeChange}
                onTextScaleChange={onTextScaleChange}
                webReadOnly={webReadOnly}
                selectedGroupId={selectedGroupId}
                groupDoc={groupDoc}
                selectedGroupRunning={selectedGroupRunning}
                selectedGroupRuntimeStatus={selectedGroupRuntimeStatus}
                sseStatus={sseStatus}
                onOpenSidebar={onOpenSidebar}
                onOpenGroupEdit={onOpenGroupEdit}
                onOpenSearch={onOpenSearch}
                searchOpen={searchOpen}
                onOpenContext={onOpenContext}
                onControlGroup={webReadOnly ? undefined : onControlGroup}
                onOpenSettings={onOpenSettings}
                canAccessAccount={canAccessAccount}
                accountLabel={accountLabel}
                onOpenAccount={onOpenAccount}
                onOpenMobileMenu={onOpenMobileMenu}
                hostStatusAllowed={hostStatusAllowed}
              />

              {!webReadOnly && canUseVoice ? <CodexVoiceMobileDock voice={codexVoice} /> : null}

              <div
                ref={contentRef}
                className={`relative flex min-h-0 flex-1 flex-col overflow-hidden transition-opacity duration-150 ${
                  isTransitioning ? "opacity-0" : "opacity-100"
                } ${overviewOpen ? "invisible" : ""}`}
                inert={overviewOpen ? true : undefined}
                onTouchStart={onTouchStart}
                onTouchEnd={onTouchEnd}
              >
                <div className="absolute inset-0 flex min-h-0 flex-col">
                  <ErrorBoundary>
                    <ChatTab
                      onMobileReadingHiddenChange={setMobileReadingHidden}
                      onMobileReadingOverlayChange={setMobileReadingOverlay}
                      workControlsHost={workControlsHost}
                      sidePanelControlsHost={sidePanelControlsHost}
                      isDark={isDark}
                      isSmallScreen={isSmallScreen}
                      readOnly={webReadOnly}
                      canCreateGroup={!!onCreateGroup}
                      mobileAppHeaderReserved={
                        !webReadOnly &&
                        canUseVoice &&
                        isCodexVoiceMobileDockVisible({
                          controller: codexVoice.controller,
                          chetWorking: Boolean(codexVoice.chet?.working),
                          chetAttention: Boolean(codexVoice.chet?.status?.start_problem),
                          unattended: mobileUnattended,
                        })
                      }
                      selectedGroupId={selectedGroupId}
                      selectedGroupRunning={selectedGroupRunning}
                      selectedGroupRuntimeStatus={selectedGroupRuntimeStatus}
                      selectedGroupActorsHydrating={selectedGroupActorsHydrating}
                      selectedGroupActorStatusProvisional={selectedGroupActorStatusProvisional}
                      groupLabelById={groupLabelById}
                      actors={actors}
                      runtimeActors={runtimeActors}
                      renderRuntimeActor={(actorId, view) => {
                        const actor = runtimeActors.find((item) => item.id === actorId) || null;
                        return (
                          <ActorTab
                            actor={actor}
                            groupId={selectedGroupId}
                            agentState={
                              (groupContext?.agent_states || []).find(
                                (item) => item.id === actorId,
                              ) || null
                            }
                            termEpoch={getTermEpoch(actorId)}
                            busy={busy}
                            isDark={isDark}
                            isSmallScreen={isSmallScreen}
                            isVisible={view.isVisible}
                            compact={view.compact}
                            onExpand={view.onExpand}
                            navigation={view.navigation}
                            onPage={view.onPage}
                            readOnly={webReadOnly}
                            actorStatusProvisional={selectedGroupActorStatusProvisional}
                            onToggleEnabled={(running) =>
                              actor && onToggleActorEnabled(actor, running)
                            }
                            onRelaunch={() => actor && onRelaunchActor(actor)}
                            onNewSession={() => actor && onNewActorSession(actor)}
                            onEdit={() => actor && onEditActor(actor)}
                            onRemove={() => actor && onRemoveActor(actor, activeTab)}
                            onInbox={() => actor && onOpenActorInbox(actor)}
                            onStatusChange={onRefreshActors}
                          />
                        );
                      }}
                      activeRuntimeActorId={activeTab !== "chat" ? activeTab : undefined}
                      recipientActors={recipientActors}
                      recipientActorsBusy={recipientActorsBusy}
                      destGroupScopeLabel={destGroupScopeLabel}
                      mentionFilter={mentionFilter}
                      mentionKind={mentionKind}
                      mentionActorScope={mentionActorScope}
                      scrollRef={eventContainerRef}
                      composerRef={composerRef}
                      fileInputRef={fileInputRef}
                      chatAtBottomRef={chatAtBottomRef}
                      appendComposerFiles={appendComposerFiles}
                      onStartGroup={onStartGroup}
                      onOpenRuntimeActor={onTabChange}
                      showMentionMenu={showMentionMenu}
                      setShowMentionMenu={setShowMentionMenu}
                      setMentionFilter={setMentionFilter}
                      setMentionKind={setMentionKind}
                      setMentionActorScope={setMentionActorScope}
                      setMentionTargetGroupId={setMentionTargetGroupId}
                    />
                  </ErrorBoundary>
                </div>
              </div>
            </>
          ))}
      </main>

      <WorkspaceNavigationDialog />
      <GroupConnectionsControl
        enabled={!webReadOnly && canAccessAccount}
        groupId={selectedGroupId}
        groups={orderedGroups}
        onOpenAccount={onOpenAccount}
        onOpenExistingSessions={(targetGroupId, closeConnections) =>
          // A pending edit may hold the workbench; on cancel the connections dialog stays open.
          requestWorkspaceNavigation(() => {
            if (!canOpenExistingSessions(targetGroupId)) return;
            closeConnections();
            onSelectGroup(targetGroupId);
            useModalStore.getState().openExistingSessions(targetGroupId);
          })
        }
      />
      <CodexVoiceOverlays
        voice={codexVoice}
        isDark={isDark}
        isSmallScreen={isSmallScreen}
        onOpenSource={onOpenVoiceSource}
      />
    </div>
    </PendingReplyNavigationContext.Provider>
  );
}
