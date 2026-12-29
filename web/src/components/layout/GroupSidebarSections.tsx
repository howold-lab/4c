import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { GroupMeta } from "../../types";
import { classNames } from "../../utils/classNames";
import { FolderIcon, PinIcon } from "../Icons";
import { Button } from "../ui/button";
import { useUIStore } from "../../stores/useUIStore";
import { useSidebarSectionsStore } from "../../stores/useSidebarSectionsStore";
import { aggregatePendingIndicator } from "../../features/pendingReplies/indicator";
import { PendingIndicatorText } from "../../features/pendingReplies/PendingIndicator";
import type { useVisiblePendingSummary } from "../../features/pendingReplies/useVisiblePendingSummary";
import { CodexVoiceCallSurface } from "../../features/codexVoice/CodexVoiceShellSurfaces";
import type { CodexVoiceShellState } from "../../features/codexVoice/useCodexVoiceShell";
import { VoiceDockZone } from "./VoiceDockZone";
import { SidebarSectionFolder } from "./SidebarSectionFolder";
import type { SidebarSplit } from "./sidebarSectionsModel";

type PendingSummary = ReturnType<typeof useVisiblePendingSummary>;

export function SidebarPinnedGroups({
  groups,
  selectedGroupId,
  pending,
  onSelectGroup,
  onWarmGroup,
  onClose,
}: {
  groups: GroupMeta[];
  selectedGroupId: string;
  pending: PendingSummary;
  onSelectGroup: (groupId: string) => void;
  onWarmGroup?: (groupId: string) => void;
  onClose: () => void;
}) {
  if (groups.length === 0) return null;
  return (
    <div className="mb-1">
      {groups.map((group) => {
        const gid = String(group.group_id || "");
        const active = gid === selectedGroupId;
        const waiting = pending
          ? aggregatePendingIndicator(pending.summaries, [group.group_id])
          : null;
        return (
          <button
            key={gid}
            type="button"
            onClick={() => {
              onSelectGroup(gid);
              if (window.matchMedia("(max-width: 767px)").matches) onClose();
            }}
            onMouseEnter={active ? undefined : () => onWarmGroup?.(gid)}
            aria-current={active ? "page" : undefined}
            className={classNames(
              "mx-2 mt-0.5 flex w-[calc(100%-1rem)] items-center gap-2 rounded-lg px-3 py-2 text-left text-sm transition-colors",
              active
                ? "bg-[var(--color-sidebar-item-active)] font-semibold text-[var(--color-text-primary)]"
                : "text-[var(--color-text-secondary)] hover:bg-[var(--color-sidebar-item-hover)] hover:text-[var(--color-text-primary)]",
            )}
            data-sidebar-pinned={gid}
          >
            <PinIcon size={15} className="shrink-0" />
            <span className="min-w-0 flex-1 truncate">{group.title || gid}</span>
            {waiting && <PendingIndicatorText indicator={waiting} />}
          </button>
        );
      })}
    </div>
  );
}

export function SidebarSectionedGroups({
  split,
  pending,
  readOnly,
  canManageSections,
  saveOrWarn,
  renderWorkingList,
}: {
  split: SidebarSplit;
  pending: PendingSummary;
  readOnly?: boolean;
  canManageSections: boolean;
  saveOrWarn: (result: Promise<boolean>) => void;
  renderWorkingList: (groups: GroupMeta[]) => ReactNode;
}) {
  const { t } = useTranslation("layout");
  const foldedSections = useSidebarSectionsStore((state) => state.collapsed);

  const visibleSections = canManageSections
    ? split.sections
    : split.sections.filter(({ groups }) => groups.length > 0);

  const renderFolder = (
    key: string,
    name: string,
    groups: GroupMeta[],
    actions?: { onRename: () => void; onDelete: () => void },
  ) => {
    const open = !foldedSections.includes(key);
    const waiting = pending
      ? aggregatePendingIndicator(
          pending.summaries,
          groups.map((group) => group.group_id),
        ) !== null
      : false;
    return (
      <SidebarSectionFolder
        key={key}
        name={name}
        count={groups.length}
        open={open}
        waiting={waiting}
        readOnly={readOnly || !canManageSections}
        onToggle={() => useSidebarSectionsStore.getState().toggleCollapsed(key)}
        onRename={actions?.onRename}
        onDelete={actions?.onDelete}
      >
        {groups.length > 0 ? renderWorkingList(groups) : null}
      </SidebarSectionFolder>
    );
  };

  return (
    <div className="space-y-1" data-sidebar-sections>
      {visibleSections.map(({ section, groups }) =>
        renderFolder(
          section.id,
          section.name,
          groups,
          canManageSections
            ? {
                onRename: () => {
                  const name = window.prompt(t("sections.renamePrompt"), section.name);
                  if (name?.trim() && name.trim() !== section.name) {
                    saveOrWarn(useSidebarSectionsStore.getState().renameSection(section.id, name));
                  }
                },
                onDelete: () => {
                  if (window.confirm(t("sections.deleteConfirm", { name: section.name }))) {
                    saveOrWarn(useSidebarSectionsStore.getState().deleteSection(section.id));
                  }
                },
              }
            : undefined,
        ),
      )}
      {split.unsectioned.length > 0 &&
        renderFolder("__unsectioned", t("sections.unsectioned"), split.unsectioned)}
    </div>
  );
}

export function SidebarEmptyState({
  readOnly,
  onCreateGroup,
  onJoinGroup,
}: {
  readOnly?: boolean;
  onCreateGroup?: () => void;
  onJoinGroup?: () => void;
}) {
  const { t } = useTranslation("layout");
  return (
    <div className="p-6 text-center">
      <div
        className={classNames(
          "w-16 h-16 mx-auto mb-4 rounded-2xl flex items-center justify-center glass-card",
          "text-[var(--color-text-tertiary)]",
        )}
      >
        <FolderIcon size={32} />
      </div>
      <div className="text-sm mb-2 font-medium text-[var(--color-text-secondary)]">
        {t("noGroupsYet")}
      </div>
      <div className="hidden md:block text-xs mb-5 max-w-[200px] mx-auto leading-relaxed text-[var(--color-text-tertiary)]">
        {t("noGroupsDescription")}
      </div>
      {!readOnly && (onCreateGroup || onJoinGroup) && (
        <div className="mt-4 md:mt-0 space-y-2">
          {onCreateGroup && (
            <Button
              type="button"
              className="w-full whitespace-normal"
              onClick={onCreateGroup}
              data-create-first-group
            >
              {t("createFirstGroup")}
            </Button>
          )}
          {onJoinGroup && (
            <Button
              type="button"
              variant="secondary"
              className="w-full whitespace-normal"
              onClick={onJoinGroup}
              data-join-group-chat
            >
              {t("joinGroupChat")}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * The sidebar's bottom tool row hosting the realtime voice entry on desktop.
 * On phones the voice entry lives beside the header menu key, so the drawer omits this row.
 */
export function SidebarToolRow({
  voice,
  collapsed,
  isDark,
}: {
  voice: CodexVoiceShellState;
  collapsed: boolean;
  isDark: boolean;
}) {
  const isSmallScreen = useUIStore((state) => state.isSmallScreen);
  const controller = voice.controller;
  const togglePanel = () => (voice.callPanelOpen ? voice.closeCallPanel() : voice.openCallPanel());
  if (isSmallScreen) return null;
  return (
    <CodexVoiceCallSurface voice={voice} isDark={isDark} presentation="anchored">
      {collapsed ? (
        <div
          className="flex shrink-0 flex-col items-center gap-1.5 border-t border-[var(--glass-border-subtle)] px-2 py-2"
          data-sidebar-tool-row="collapsed"
        >
          <VoiceDockZone controller={controller} variant="collapsed" onOpenPanel={togglePanel} />
        </div>
      ) : (
        <div
          // Right inset clears the 8px sidebar resize handle while the voice entry spans the full row.
          className="flex h-14 shrink-0 items-center border-t border-[var(--glass-border-subtle)] pl-2 pr-2.5"
          data-sidebar-tool-row="row"
        >
          <VoiceDockZone controller={controller} variant="row" onOpenPanel={togglePanel} />
        </div>
      )}
    </CodexVoiceCallSurface>
  );
}
