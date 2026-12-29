import { useUIStore } from "../../stores/useUIStore";
import { PanelLeftOpen } from "lucide-react";
import { groupConnectionCount } from "../../features/connect/protocol";
import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { instanceName } from "../../features/connect/instanceName";
import { useTranslation } from "react-i18next";
import { GroupMeta } from "../../types";
import { classNames } from "../../utils/classNames";
import type { GroupControl } from "../../utils/groupControls";
import { groupRunMenuActions } from "./groupRunMenuActions";
import { getGroupStatusFromSource } from "../../utils/groupStatus";
import {
  CloseIcon,
  EditIcon,
  ChevronDownIcon,
  ChevronLeftIcon,
  ClockIcon,
  GroupDeleteIcon,
  InboxIcon,
  PlusIcon,
} from "../Icons";
import { GroupSidebarSectionHeader } from "./GroupSidebarSectionHeader";
import { SidebarBrandName } from "./SidebarBrandName";
import { GroupSidebarItem } from "./GroupSidebarItem";
import { GroupSidebarSortableList } from "./GroupSidebarSortableList";
import { useBrandingStore } from "../../stores";
import { resolveThemeAwareLogoUrl } from "../../utils/branding";
import { Button } from "../ui/button";
import { IconButton } from "../ui/icon-button";
import { framedTouchIconKey } from "../ui/toolbarKey";
import {
  getSidebarReorderActivation,
  groupSidebarButtonClass,
  groupSidebarListClass,
  groupSidebarRowClass,
  groupSidebarScrollClass,
} from "./groupSidebarModel";
import { ChetSidebarSection } from "./ChetSidebarSection";
import type { CodexVoiceShellState } from "../../features/codexVoice/useCodexVoiceShell";
import {
  SidebarEmptyState,
  SidebarPinnedGroups,
  SidebarSectionedGroups,
  SidebarToolRow,
} from "./GroupSidebarSections";
import { useSidebarSectionsController } from "./useSidebarSectionsController";
import { subsetMoveToFull } from "./sidebarSectionsModel";
import { SidebarResizeHandle } from "./SidebarResizeHandle";
import { SidebarMobileOverlay } from "./SidebarMobileOverlay";
import { ConnectSidebar } from "../../features/connect/ConnectSidebar";
import type { ConnectWorkbench } from "../../features/connect/useConnectWorkbench";

import { useVisiblePendingSummary } from "../../features/pendingReplies/useVisiblePendingSummary";
import {
  aggregatePendingIndicator,
  pendingIndicatorSummaryLabel,
} from "../../features/pendingReplies/indicator";
import { PendingIndicatorText } from "../../features/pendingReplies/PendingIndicator";
import { useModalA11y } from "../../hooks/useModalA11y";

export interface GroupSidebarProps {
  connect?: ConnectWorkbench;
  orderedGroups: GroupMeta[];
  archivedGroupIds: string[];
  selectedGroupId: string;
  isOpen: boolean;
  isCollapsed: boolean;
  sidebarWidth: number;
  isDark: boolean;
  readOnly?: boolean;
  codexVoice?: CodexVoiceShellState;
  /** Content on the sidebar's bottom edge while it is expanded, such as the host readings. */
  footer?: ReactNode;
  onSelectGroup: (groupId: string) => void;
  onWarmGroup?: (groupId: string) => void;
  onCreateGroup?: () => void;
  onJoinGroup?: () => void;
  onClose: () => void;
  onToggleCollapse: () => void;
  onResizeWidth: (width: number) => void;
  onReorderSection: (section: "working" | "archived", fromIndex: number, toIndex: number) => void;
  onArchiveGroup: (groupId: string) => void;
  onRestoreGroup: (groupId: string) => void;
  onOpenGroupConnections?: (groupId: string) => void;
  /** Open a group's Automation settings from its menu; omitted for read-only viewers. */
  onOpenGroupAutomation?: (groupId: string) => void;
  /** Open a group's edit dialog (rename/details) from its menu; omitted for read-only viewers. */
  onEditGroup?: (groupId: string) => void;
  /** The entry to the list of requests from every Group; shown where those requests are. */
  pendingInbox?: { active: boolean; onOpen: () => void };
  /** Launch/pause/stop a group from its menu; omitted for read-only viewers. */
  onControlGroup?: (groupId: string, control: GroupControl) => void;
  /** Delete a group from its menu; the handler owns the confirmation. */
  onDeleteGroup?: (groupId: string) => void;
  /** Open the specified Chet in the main workspace (null for the default Chet). */
  onSelectChet?: (chetId: string | null) => void;
}

export function GroupSidebar({
  connect,
  orderedGroups,
  archivedGroupIds,
  selectedGroupId,
  isOpen,
  isCollapsed,
  sidebarWidth,
  isDark,
  readOnly,
  codexVoice,
  footer,
  onSelectGroup,
  onWarmGroup,
  onCreateGroup,
  onJoinGroup,
  onClose,
  onToggleCollapse,
  onResizeWidth,
  onReorderSection,
  onArchiveGroup,
  onRestoreGroup,
  onOpenGroupConnections,
  onOpenGroupAutomation,
  onEditGroup,
  onControlGroup,
  onDeleteGroup,
  onSelectChet,
  pendingInbox,
}: GroupSidebarProps) {
  const { t } = useTranslation("layout");
  const pending = useVisiblePendingSummary();
  const controlsBusy = useUIStore((state) => state.busy.startsWith("group-"));
  const branding = useBrandingStore((s) => s.branding);
  const logoSrc = resolveThemeAwareLogoUrl(branding.logo_icon_url, isDark);
  const isSmallScreen = useUIStore((state) => state.isSmallScreen);
  const drawerOpen = isSmallScreen && isOpen;
  const drawerCloseRef = useRef<HTMLButtonElement>(null);
  const sidebarId = useId();
  const { modalRef: sidebarRef } = useModalA11y<HTMLElement>(drawerOpen, onClose, {
    initialFocusRef: drawerCloseRef,
    preventReturnScroll: true,
  });
  const prevSmallScreenRef = useRef(isSmallScreen);
  // Only close the mobile drawer when transitioning from small to large screens, never on initial desktop mount.
  useEffect(() => {
    const wasSmallScreen = prevSmallScreenRef.current;
    prevSmallScreenRef.current = isSmallScreen;
    if (wasSmallScreen && !isSmallScreen && isOpen) onClose();
  }, [isSmallScreen, isOpen, onClose]);
  const dragStateRef = useRef<{ startX: number; startWidth: number } | null>(null);
  const [isResizing, setIsResizing] = useState(false);
  const archivedSet = useMemo(() => new Set(archivedGroupIds), [archivedGroupIds]);
  const workingGroups = useMemo(
    () => orderedGroups.filter((g) => !archivedSet.has(String(g.group_id || "").trim())),
    [archivedSet, orderedGroups],
  );
  const archivedGroups = useMemo(
    () => orderedGroups.filter((g) => archivedSet.has(String(g.group_id || "").trim())),
    [archivedSet, orderedGroups],
  );
  const canManageSections = !readOnly && Boolean(onDeleteGroup);
  const { split, saveOrWarn, sectionActionsFor } = useSidebarSectionsController({
    workingGroups,
    archivedSet,
    canManageSections,
  });
  const canCreateGroup = !readOnly && Boolean(onCreateGroup);
  const showWorkingGroupsHeader =
    !isCollapsed &&
    (orderedGroups.length > 0
      ? canCreateGroup || (!readOnly && Boolean(codexVoice))
      : !readOnly && Boolean(codexVoice));
  const archivedPending = pending
    ? aggregatePendingIndicator(
        pending.summaries,
        archivedGroups.map((group) => group.group_id),
      )
    : null;
  const totalPending = pending
    ? aggregatePendingIndicator(
        pending.summaries,
        orderedGroups.map((group) => group.group_id),
      )
    : null;
  // Where the entry is offered, the total sits on it and nowhere else in the sidebar.
  const inboxEntry = pending && pendingInbox ? pendingInbox : null;
  const expandPending = inboxEntry ? null : totalPending;
  const collapsedGroups = useMemo(() => {
    if (!isCollapsed) return workingGroups;
    const selectedArchived = archivedGroups.find(
      (g) => String(g.group_id || "").trim() === String(selectedGroupId || "").trim(),
    );
    return selectedArchived ? [...workingGroups, selectedArchived] : workingGroups;
  }, [archivedGroups, isCollapsed, selectedGroupId, workingGroups]);
  const [archivedOpen, setArchivedOpen] = useState(
    () =>
      archivedGroups.some(
        (g) => String(g.group_id || "").trim() === String(selectedGroupId || "").trim(),
      ) ||
      (orderedGroups.length > 0 && workingGroups.length === 0 && archivedGroups.length > 0),
  );
  const selectedArchived = useMemo(
    () =>
      archivedGroups.some(
        (g) => String(g.group_id || "").trim() === String(selectedGroupId || "").trim(),
      ),
    [archivedGroups, selectedGroupId],
  );
  const autoArchivedOpen =
    selectedArchived ||
    (orderedGroups.length > 0 && workingGroups.length === 0 && archivedGroups.length > 0);
  const archivedPanelOpen = archivedOpen || autoArchivedOpen;

  useEffect(() => {
    if (!isResizing) return undefined;

    const handlePointerMove = (event: PointerEvent) => {
      const drag = dragStateRef.current;
      if (!drag) return;
      onResizeWidth(drag.startWidth + (event.clientX - drag.startX));
    };

    const finishResize = () => {
      dragStateRef.current = null;
      setIsResizing(false);
      document.body.style.removeProperty("cursor");
      document.body.style.removeProperty("user-select");
    };

    window.addEventListener("pointermove", handlePointerMove);
    window.addEventListener("pointerup", finishResize);
    window.addEventListener("pointercancel", finishResize);
    return () => {
      window.removeEventListener("pointermove", handlePointerMove);
      window.removeEventListener("pointerup", finishResize);
      window.removeEventListener("pointercancel", finishResize);
      finishResize();
    };
  }, [isResizing, onResizeWidth]);

  const handleResizeStart = useCallback(
    (event: React.PointerEvent<HTMLDivElement>) => {
      if (isCollapsed) return;
      event.preventDefault();
      event.stopPropagation();
      dragStateRef.current = {
        startX: event.clientX,
        startWidth: sidebarRef.current?.getBoundingClientRect().width || sidebarWidth,
      };
      setIsResizing(true);
      document.body.style.setProperty("cursor", "col-resize");
      document.body.style.setProperty("user-select", "none");
    },
    [isCollapsed, sidebarRef, sidebarWidth],
  );

  const runActionsFor = useCallback(
    (group: GroupMeta) => {
      if (readOnly) return [];
      const gid = String(group.group_id || "");
      const runActions = onControlGroup
        ? groupRunMenuActions(
            getGroupStatusFromSource(group).key,
            t,
            (control) => onControlGroup(gid, control),
            controlsBusy,
          )
        : [];
      // Automation schedules what the group runs, so it sits with the run controls.
      const automation = onOpenGroupAutomation
        ? [
            {
              label: t("groupAutomation"),
              icon: <ClockIcon size={15} />,
              section: "run",
              onClick: () => onOpenGroupAutomation(gid),
            },
          ]
        : [];
      const edit =
        onEditGroup && !group.shared?.read_only
          ? [
              {
                label: t("editGroup"),
                icon: <EditIcon size={15} />,
                section: "edit",
                itemKey: "edit-group",
                onClick: () => onEditGroup(gid),
              },
            ]
          : [];
      return [...runActions, ...automation, ...edit];
    },
    [onControlGroup, onEditGroup, onOpenGroupAutomation, readOnly, t, controlsBusy],
  );

  const trailingActionsFor = useCallback(
    (group: GroupMeta) => {
      if (readOnly) return [];
      const gid = String(group.group_id || "");
      const sectionItems = sectionActionsFor(gid);
      if (!onDeleteGroup) return sectionItems;
      return [
        ...sectionItems,
        {
          label: t("deleteGroup"),
          disabled: controlsBusy,
          icon: <GroupDeleteIcon size={15} />,
          tone: "danger" as const,
          section: "danger",
          onClick: () => onDeleteGroup(gid),
        },
      ];
    },
    [onDeleteGroup, readOnly, sectionActionsFor, t, controlsBusy],
  );

  const renderGroupList = useCallback(
    (groups: GroupMeta[], section: "working" | "archived") => {
      const isArchivedSection = section === "archived";
      const menuActionLabel = isArchivedSection ? t("restoreGroup") : t("archiveGroup");
      const handleMenuAction = (gid: string) => {
        if (isArchivedSection) {
          onRestoreGroup(gid);
          return;
        }
        setArchivedOpen(true);
        onArchiveGroup(gid);
      };
      // A section shows part of the working list; map its moves back onto the whole list.
      const reorder =
        section === "working" && groups !== workingGroups
          ? (_: "working" | "archived", fromIndex: number, toIndex: number) => {
              const mapped = subsetMoveToFull(groups, workingGroups, fromIndex, toIndex);
              if (mapped) onReorderSection("working", mapped[0], mapped[1]);
            }
          : onReorderSection;
      if (getSidebarReorderActivation({ isCollapsed, readOnly }) !== "disabled") {
        return (
          <GroupSidebarSortableList
            groups={groups}
            section={section}
            selectedGroupId={selectedGroupId}
            isDark={isDark}
            isCollapsed={false}
            readOnly={readOnly}
            menuActionLabel={menuActionLabel}
            connectionsLabel={t("groupConnections.title")}
            onOpenConnections={onOpenGroupConnections}
            connectionSummary={connect?.groupConnections}
            menuAriaLabel={t("groupActions")}
            reorderInstructions={t("reorderWithKeyboard")}
            onMenuAction={handleMenuAction}
            runActionsFor={runActionsFor}
            trailingActionsFor={trailingActionsFor}
            onReorderSection={reorder}
            onSelectGroup={onSelectGroup}
            onWarmGroup={onWarmGroup}
            onClose={onClose}
          />
        );
      }
      return (
        <div className={groupSidebarListClass(isCollapsed, true)}>
          {groups.map((g) => {
            const gid = String(g.group_id || "");
            return (
              <GroupSidebarItem
                key={gid}
                group={g}
                isActive={gid === selectedGroupId}
                isCollapsed={isCollapsed}
                isArchived={isArchivedSection}
                connectionsLabel={t("groupConnections.title")}
                connection={groupConnectionCount(connect?.groupConnections, gid)}
                onOpenConnections={
                  onOpenGroupConnections ? () => onOpenGroupConnections(gid) : undefined
                }
                menuActionLabel={isCollapsed ? undefined : menuActionLabel}
                menuAriaLabel={isCollapsed ? undefined : `${t("groupActions")} · ${g.title || gid}`}
                onMenuAction={isCollapsed ? undefined : () => handleMenuAction(gid)}
                runActions={isCollapsed ? undefined : runActionsFor(g)}
                trailingActions={isCollapsed ? undefined : trailingActionsFor(g)}
                onSelect={() => {
                  onSelectGroup(gid);
                  if (window.matchMedia("(max-width: 767px)").matches) onClose();
                }}
                onWarm={gid === selectedGroupId ? undefined : () => onWarmGroup?.(gid)}
              />
            );
          })}
        </div>
      );
    },
    [
      isCollapsed,
      isDark,
      onArchiveGroup,
      onClose,
      onReorderSection,
      onRestoreGroup,
      onOpenGroupConnections,
      connect?.groupConnections,
      onSelectGroup,
      onWarmGroup,
      readOnly,
      runActionsFor,
      selectedGroupId,
      t,
      trailingActionsFor,
      workingGroups,
    ],
  );

  return (
    <>
      <aside
        id={sidebarId}
        data-sidebar-collapsed={isCollapsed || undefined}
        ref={sidebarRef}
        role={drawerOpen ? "dialog" : undefined}
        aria-modal={drawerOpen || undefined}
        aria-label={drawerOpen ? t("workingGroups") : undefined}
        inert={(isSmallScreen && !isOpen) || undefined}
        className={classNames(
          "h-full min-h-0 flex flex-col glass-sidebar",
          "fixed inset-y-0 left-0 z-50 md:relative md:inset-auto md:z-40",
          isCollapsed ? "w-[60px]" : "w-[min(85vw,320px)] md:w-[var(--sidebar-width)]",
          isOpen ? "translate-x-0" : "-translate-x-full",
          "md:translate-x-0",
        )}
      >
        {/* Header */}
        <div
          data-sidebar-header=""
          data-tauri-drag-region="deep"
          className="flex h-14 min-h-[44px] shrink-0 items-center md:h-11 md:min-h-0 [@media(pointer:coarse)]:min-h-[44px] border-b border-[var(--glass-border-subtle)] px-3"
        >
          <div
            className={classNames(
              "@container/brand flex w-full items-center gap-1.5",
              isCollapsed ? "justify-center" : "justify-between",
            )}
          >
            <div
              className={classNames(
                "flex min-w-0 flex-1 items-center",
                isCollapsed ? "justify-center" : "gap-3 @max-[13rem]/brand:gap-2",
              )}
            >
              <div
                data-sidebar-brand-logo=""
                className={classNames(
                  "flex items-center justify-center overflow-hidden rounded-xl bg-transparent",
                  "w-8 h-8 shrink-0",
                  "text-[rgb(35,36,37)] dark:text-white",
                )}
              >
                <img
                  src={logoSrc}
                  alt={`${branding.product_name} logo`}
                  className={classNames("object-contain", isCollapsed ? "w-6 h-6" : "h-7 w-7")}
                />
              </div>
              {!isCollapsed && (
                <SidebarBrandName
                  productName={branding.product_name}
                  instanceLabel={
                    connect?.ownInstance
                      ? instanceName(connect.ownInstance, connect.instances)
                      : undefined
                  }
                  instanceOrigin={connect?.ownInstance?.public_origin}
                />
              )}
            </div>

            {!isCollapsed && (
              <div className="flex shrink-0 items-center gap-2">
                {/* Collapse button - desktop only */}
                <IconButton
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="hidden text-[var(--color-text-tertiary)] md:inline-flex"
                  onClick={onToggleCollapse}
                  label={t("collapseSidebar")}
                >
                  <ChevronLeftIcon size={16} />
                </IconButton>
                {/* Close button - mobile only, the same framed key as the Chet row's keys */}
                <IconButton
                  ref={drawerCloseRef}
                  type="button"
                  variant="secondary"
                  size="sm"
                  className={`text-[var(--color-text-primary)] md:hidden ${framedTouchIconKey}`}
                  onClick={onClose}
                  label={t("closeSidebar")}
                >
                  <CloseIcon size={18} />
                </IconButton>
              </div>
            )}
          </div>
        </div>

        {/* Keep navigation actions visually distinct from the workspace shortcuts. */}
        {isCollapsed && (
          <div className="sidebar-rail-tools">
            <IconButton
              type="button"
              variant="ghost"
              size="rail"
              className="sidebar-rail-action"
              onClick={onToggleCollapse}
              label={
                expandPending
                  ? `${t("expandSidebar")} · ${pendingIndicatorSummaryLabel(t, expandPending)}`
                  : t("expandSidebar")
              }
            >
              <PanelLeftOpen size={18} strokeWidth={1.65} aria-hidden="true" />
              {expandPending && (
                <span className="absolute -right-1 -top-1">
                  <PendingIndicatorText indicator={expandPending} />
                </span>
              )}
            </IconButton>
            {inboxEntry ? (
              <IconButton
                type="button"
                variant="ghost"
                size="rail"
                className="sidebar-rail-action"
                aria-current={inboxEntry.active ? "page" : undefined}
                data-sidebar-pending-inbox="collapsed"
                onClick={inboxEntry.onOpen}
                label={
                  totalPending
                    ? `${t("pendingInbox")} · ${pendingIndicatorSummaryLabel(t, totalPending)}`
                    : t("pendingInbox")
                }
              >
                <InboxIcon size={18} />
                {totalPending && (
                  <span className="absolute -right-1 -top-1">
                    <PendingIndicatorText indicator={totalPending} />
                  </span>
                )}
              </IconButton>
            ) : null}
            {!readOnly && onCreateGroup && (
              <IconButton
                type="button"
                variant="ghost"
                size="rail"
                className="sidebar-rail-action"
                data-sidebar-new-group
                onClick={onCreateGroup}
                label={t("createNewGroup")}
              >
                <PlusIcon size={18} />
              </IconButton>
            )}
          </div>
        )}

        {!isCollapsed && inboxEntry ? (
          <div className="px-2 pt-2">
            <div
              data-sidebar-pending-inbox=""
              className={classNames(
                groupSidebarRowClass,
                inboxEntry.active ? "glass-group-item-active" : "glass-group-item",
              )}
            >
              <button
                type="button"
                aria-current={inboxEntry.active ? "page" : undefined}
                className={classNames(groupSidebarButtonClass, "gap-2")}
                onClick={inboxEntry.onOpen}
              >
                <InboxIcon size={16} className="shrink-0 text-[var(--color-text-secondary)]" />
                <span
                  className={classNames(
                    "min-w-0 truncate text-[0.9375rem] leading-[1.3333]",
                    inboxEntry.active
                      ? "font-semibold text-[rgb(35,36,37)] dark:text-white"
                      : "font-normal text-[var(--color-text-primary)]",
                  )}
                >
                  {t("pendingInbox")}
                </span>
              </button>
              {totalPending ? (
                <div className="flex shrink-0 items-center justify-end pr-1">
                  <PendingIndicatorText indicator={totalPending} />
                </div>
              ) : null}
            </div>
          </div>
        ) : null}

        {/* Scrollable rail: Chet sits above Working Groups so it stays visible with many groups. */}
        {!isCollapsed && !showWorkingGroupsHeader && <GroupSidebarSectionHeader />}
        <div className={groupSidebarScrollClass(isCollapsed)}>
          {!readOnly && codexVoice ? (
            <ChetSidebarSection
              voice={codexVoice}
              isCollapsed={isCollapsed}
              isDark={isDark}
              onSelectChet={(chetId) => {
                if (onSelectChet) onSelectChet(chetId);
                else codexVoice.openChet(chetId);
                if (window.matchMedia("(max-width: 767px)").matches) onClose();
              }}
            />
          ) : null}

          {showWorkingGroupsHeader ? (
            <div
              data-sidebar-groups-header=""
              className="mb-1 flex items-center justify-between gap-2 px-2"
            >
              <span className="text-xs font-medium text-[var(--color-text-tertiary)]">
                {t("workingGroups")}
              </span>
              {canCreateGroup ? (
                <IconButton
                  type="button"
                  variant="ghost"
                  size="sm"
                  className="h-6 w-6 min-h-6 min-w-6 rounded-md text-[var(--color-text-tertiary)] hover:text-[var(--color-text-primary)] pointer-coarse:h-9 pointer-coarse:w-9"
                  onClick={onCreateGroup}
                  label={t("createNewGroup")}
                  data-sidebar-new-group
                >
                  <PlusIcon size={14} aria-hidden="true" />
                </IconButton>
              ) : null}
            </div>
          ) : null}

          {!isCollapsed && (
            <SidebarPinnedGroups
              groups={split.pinned}
              selectedGroupId={selectedGroupId}
              pending={pending}
              onSelectGroup={onSelectGroup}
              onWarmGroup={onWarmGroup}
              onClose={onClose}
            />
          )}

          {isCollapsed ? (
            renderGroupList(collapsedGroups, "working")
          ) : split.hasSections ? (
            <SidebarSectionedGroups
              split={split}
              pending={pending}
              readOnly={readOnly}
              canManageSections={canManageSections}
              saveOrWarn={saveOrWarn}
              renderWorkingList={(groups) => renderGroupList(groups, "working")}
            />
          ) : (
            renderGroupList(split.pinned.length ? split.unsectioned : workingGroups, "working")
          )}

          {!isCollapsed && archivedGroups.length > 0 && (
            <div className="mt-2">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="w-full justify-between px-2 text-[var(--color-text-primary)]"
                onClick={() => setArchivedOpen((prev) => !prev)}
                aria-expanded={archivedPanelOpen}
              >
                <div className="flex items-center gap-2 min-w-0">
                  <span className="text-xs font-medium text-[var(--color-text-tertiary)]">
                    {t("archivedGroups")}
                  </span>
                  <span className="px-2 py-0.5 rounded-full text-xs font-semibold bg-[var(--glass-panel-bg)] text-[var(--color-text-secondary)]">
                    {archivedGroups.length}
                  </span>
                  {archivedPending && <PendingIndicatorText indicator={archivedPending} />}
                </div>
                <ChevronDownIcon
                  size={16}
                  className={classNames(
                    "transition-transform",
                    archivedPanelOpen ? "rotate-180" : "",
                  )}
                />
              </Button>
              {archivedPanelOpen && (
                <div className="mt-2">{renderGroupList(archivedGroups, "archived")}</div>
              )}
            </div>
          )}

          {/* Empty state */}
          {!orderedGroups.length && !isCollapsed && (
            <SidebarEmptyState
              readOnly={readOnly}
              onCreateGroup={onCreateGroup}
              onJoinGroup={onJoinGroup}
            />
          )}
        </div>

        {connect ? (
          <ConnectSidebar
            workbench={connect}
            collapsed={isCollapsed}
            onSelected={() => {
              if (window.matchMedia("(max-width: 767px)").matches) onClose();
            }}
          />
        ) : null}

        {!readOnly && codexVoice ? (
          <SidebarToolRow voice={codexVoice} collapsed={isCollapsed} isDark={isDark} />
        ) : null}

        {/* System readings sit on the bottom edge, below the controls. */}
        {!isCollapsed ? footer : null}

        {!isCollapsed && (
          <SidebarResizeHandle
            width={sidebarWidth}
            controls={sidebarId}
            onResize={onResizeWidth}
            resizing={isResizing}
            label={t("resizeSidebar")}
            onPointerDown={handleResizeStart}
          />
        )}
      </aside>

      <SidebarMobileOverlay open={drawerOpen} onClose={onClose} />
    </>
  );
}
