import { GroupConnectionsPanel } from "./GroupConnectionsPanel";
import { ExistingSessionsHint } from "./ExistingSessionsHint";
export { GroupConnectionsPanel } from "./GroupConnectionsPanel";
import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useModalStore } from "../../stores/useModalStore";
import { useChatObscuringView } from "../../hooks/useChatObscuringView";
import { SelectMenu } from "../../components/ui/select-menu";
import { Dialog, DialogContent, DialogTitle, DialogDescription } from "../../components/ui/dialog";
import type { GroupMeta } from "../../types";

export function GroupConnectionsControl({
  enabled,
  groupId,
  groups,
  onOpenAccount,
  onOpenExistingSessions,
}: {
  enabled: boolean;
  groupId: string;
  groups: GroupMeta[];
  onOpenAccount: () => void;
  /** Leaves this dialog for the target Group's Add Agent → existing sessions page. */
  onOpenExistingSessions: (groupId: string, closeConnections: () => void) => void;
}) {
  const requestedGroup = useModalStore((state) => state.groupConnectionsId);
  const setGroupConnections = useModalStore((state) => state.setGroupConnections);
  const [invitation, setInvitation] = useState(() => {
    const id = new URLSearchParams(window.location.search).get("connect_invite") || "";
    return /^[a-f0-9-]{36}$/.test(id) ? id : "";
  });
  const close = () => {
    setGroupConnections(null);
    setInvitation("");
    if (invitation) {
      const url = new URL(window.location.href);
      url.searchParams.delete("connect_invite");
      window.history.replaceState(window.history.state, "", url);
    }
  };
  if (!enabled || (!requestedGroup && !invitation)) return null;
  return (
    <GroupConnectionsDialog
      key={requestedGroup || "invitation"}
      groupId={requestedGroup || groupId}
      groups={groups}
      invitation={invitation}
      onClose={close}
      onOpenAccount={onOpenAccount}
      onOpenExistingSessions={(target) => onOpenExistingSessions(target, close)}
    />
  );
}

function GroupConnectionsDialog({
  groupId,
  groups,
  invitation,
  onClose,
  onOpenAccount,
  onOpenExistingSessions,
}: {
  groupId: string;
  groups: GroupMeta[];
  invitation: string;
  onClose: () => void;
  onOpenAccount: () => void;
  onOpenExistingSessions: (groupId: string) => void;
}) {
  const { t } = useTranslation("layout");
  useChatObscuringView(true);
  const returnFocus = useRef(document.activeElement as HTMLElement | null);
  const [chosen, setChosen] = useState("");
  const current = chosen || groupId || (invitation ? groups[0]?.group_id : "") || "";
  const currentTitle = groups.find((group) => group.group_id === current)?.title || current;
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        className="w-[min(calc(100vw-2.5rem),74rem)] max-h-[calc(100dvh-2.5rem)] gap-0 p-0 max-sm:h-[calc(100dvh-1rem)] max-sm:max-h-[calc(100dvh-1rem)] max-sm:w-[calc(100vw-1rem)] sm:h-[min(calc(100dvh-3rem),52rem)]"
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (document.activeElement === document.body && returnFocus.current?.isConnected)
            returnFocus.current.focus();
        }}
      >
        <header className="shrink-0 space-y-1 px-4 pb-3 pt-4 sm:px-7 sm:pb-3.5 sm:pt-6">
          <DialogTitle
            title={`${t("groupConnections.title")} · ${currentTitle}`}
            className="line-clamp-2 break-words pr-8 text-base font-semibold [overflow-wrap:anywhere] sm:text-xl"
          >
            {t("groupConnections.title")} · {currentTitle}
          </DialogTitle>
          <DialogDescription className="text-xs leading-relaxed text-[var(--color-text-secondary)] sm:text-sm">
            {t("groupConnections.description")}
          </DialogDescription>
          {invitation && (
            <div className="pt-2">
              <SelectMenu
                value={current}
                options={groups.map((group) => ({
                  value: group.group_id,
                  label: group.title || group.group_id,
                }))}
                onChange={setChosen}
                ariaLabel={t("groupConnections.localGroup")}
                align="start"
                className="w-full sm:max-w-md"
                contentClassName="w-[var(--radix-popover-trigger-width)]"
                triggerProps={{ "data-connect-group-select": "true" }}
              />
            </div>
          )}
        </header>
        {/* 主区域独立承载 Tab 与滚动内容，避免切 Tab 时弹窗高度跳动。 */}
        <div
          role="region"
          aria-label={t("groupConnections.title")}
          tabIndex={0}
          className="flex min-h-0 flex-1 flex-col overflow-hidden px-4 sm:px-7"
        >
          <GroupConnectionsPanel
            key={current}
            groupId={current}
            groupTitle={currentTitle}
            invitation={invitation}
            fill
            onOpenAccount={() => {
              onClose();
              onOpenAccount();
            }}
          />
        </div>
        {/* 次要快捷入口收纳到底栏，避免抢占头部主操作视线；邀请复核流程中隐藏。 */}
        {!invitation && current && (
          <ExistingSessionsHint variant="footer" onOpen={() => onOpenExistingSessions(current)} />
        )}
      </DialogContent>
    </Dialog>
  );
}
