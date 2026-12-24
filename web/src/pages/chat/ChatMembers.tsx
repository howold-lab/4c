import { useEffect, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { Bot, Check, Crown, UserPlus, UsersRound } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { Dialog, DialogSheetContent, DialogTitle } from "../../components/ui/dialog";
import { IconButton } from "../../components/ui/icon-button";
import { useChatObscuringView } from "../../hooks/useChatObscuringView";
import { useMediaQuery } from "../../hooks/useMediaQuery";
import { useComposerStore, useGroupStore, useModalStore, useUIStore } from "../../stores";
import type { Actor } from "../../types";
import { classNames } from "../../utils/classNames";
import { fetchGroup } from "../../services/api/groups";
import "./chatMembers.css";

type Props = {
  groupId: string;
  actors: Actor[];
  header: HTMLElement;
  compact: boolean;
  canSelect: boolean;
  selected: string[];
  composer: RefObject<HTMLTextAreaElement | null>;
};

type Entry = { id: string; title?: string | null; enabled?: boolean };

export function ChatMembers({
  groupId,
  actors,
  header,
  compact,
  canSelect,
  selected,
  composer,
}: Props) {
  const { t } = useTranslation(["chat", "layout"]);
  const shared = useGroupStore((s) =>
    s.groupDoc?.group_id === groupId ? s.groupDoc.shared_group : undefined,
  );
  // 仅非只读管理员群主可见邀请入口，与 GroupConnectionsControl 权限保持一致。
  const canManageConnections = useUIStore((s) => s.isWebAdmin === true && !s.webReadOnly);
  const wide = useMediaQuery("(min-width: 1100px)") && !compact;
  const [collapsed, setCollapsed] = useState(false);
  const [sheet, setSheet] = useState(false);
  const choosing = useRef(false);
  const available = !!shared && !shared.read_only;
  const canInvite = available && shared.owner === true && canManageConnections;
  const open = available && (wide ? !collapsed : sheet);
  useChatObscuringView(!wide && open);
  useEffect(() => {
    if (wide || !available) setSheet(false);
  }, [wide, available]);
  // People can join or leave without sending a message or an agent card.
  // Reconcile only this active share and never replace a newer Group snapshot.
  useEffect(() => {
    if (!available) return;
    const controller = new AbortController();
    const refresh = async () => {
      if (document.hidden) return;
      const before = useGroupStore.getState().groupDoc;
      if (before?.group_id !== groupId) return;
      const result = await fetchGroup(groupId, { noCache: true, signal: controller.signal });
      const current = useGroupStore.getState();
      if (
        controller.signal.aborted ||
        !result.ok ||
        result.result.group.group_id !== groupId ||
        current.groupDoc?.shared_group !== before.shared_group ||
        current.groupDoc?.group_id !== groupId
      )
        return;
      const next = result.result.group.shared_group;
      if (JSON.stringify(next) !== JSON.stringify(before.shared_group)) {
        current.setGroupDoc({ ...current.groupDoc, shared_group: next });
      }
    };
    const timer = window.setInterval(refresh, 15000);
    return () => {
      window.clearInterval(timer);
      controller.abort();
    };
  }, [available, groupId]);
  if (!available) return null;

  function choose(id: string) {
    const state = useComposerStore.getState();
    if (
      !canSelect ||
      state.activeGroupId !== groupId ||
      state.replyTarget ||
      (state.destGroupId && state.destGroupId !== groupId)
    )
      return;
    state.setToText(id);
    if (wide) composer.current?.focus();
    else {
      choosing.current = true;
      setSheet(false);
    }
  }

  const rowClass =
    "flex w-full min-w-0 items-center gap-2 rounded-lg px-2 py-1.5 text-left text-sm pointer-coarse:min-h-11";
  function row(entry: Entry, person?: { owner?: boolean; self?: boolean }) {
    const label = entry.title?.trim() || entry.id;
    const active = !person && selected.includes(entry.id);
    const selectable = !person && canSelect && entry.enabled !== false;
    const content = (
      <>
        {person ? (
          <span
            aria-hidden
            className="grid size-7 shrink-0 place-items-center rounded-full bg-[var(--glass-tab-bg)] font-medium uppercase"
          >
            {Array.from(label)[0]}
          </span>
        ) : (
          <Bot
            aria-hidden
            size={17}
            strokeWidth={1.6}
            className="shrink-0 text-[var(--color-text-secondary)]"
          />
        )}
        <span className="min-w-0 flex-1">
          <span className={classNames("block truncate", person && "font-medium")}>{label}</span>
          {entry.title && label !== entry.id && (
            <span className="block truncate text-xs text-[var(--color-text-secondary)]">
              {entry.id}
            </span>
          )}
        </span>
        {person?.self && (
          <span className="shrink-0 text-xs text-[var(--color-text-secondary)]">
            {t("memberList.you")}
          </span>
        )}
        {person?.owner && (
          <span title={t("memberList.owner")}>
            <Crown size={15} aria-label={t("memberList.owner")} />
          </span>
        )}
        {entry.enabled === false && (
          <span className="shrink-0 text-xs">{t("memberList.disabled")}</span>
        )}
        {active && <Check aria-hidden size={15} />}
      </>
    );
    const title = label === entry.id ? entry.id : label + " · " + entry.id;
    return selectable ? (
      <button
        key={entry.id}
        type="button"
        title={t("memberList.select", { name: title })}
        className={classNames(
          rowClass,
          "hover:bg-[var(--glass-tab-bg-hover)]",
          active && "bg-[var(--glass-accent-bg)]",
        )}
        aria-pressed={active}
        onClick={() => choose(entry.id)}
      >
        {content}
      </button>
    ) : (
      <div
        key={entry.id}
        title={title}
        className={classNames(
          rowClass,
          entry.enabled === false && "text-[var(--color-text-secondary)]",
        )}
      >
        {content}
      </div>
    );
  }

  const people = (shared.people ?? []).filter((p) => !p.removed && p.handle !== shared.handle);
  const list = (
    <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-2 pb-4 text-[var(--color-text-primary)]">
      {people.map((person) => {
        const agents = shared.agents?.filter((a) => a.handle === person.handle) ?? [];
        return (
          <section key={person.handle} className="mb-3">
            {row({ id: person.handle, title: person.name }, person)}
            {agents.length > 0 && (
              <div className="ml-5 border-l border-[var(--glass-border-subtle)] pl-1">
                {agents.map((a) => row(a))}
              </div>
            )}
          </section>
        );
      })}
      {row({ id: shared.handle }, { self: true, owner: shared.owner })}
      {actors.length > 0 && (
        <div className="ml-5 border-l border-[var(--glass-border-subtle)] pl-1">
          {actors.map((a) => row(a))}
        </div>
      )}
    </div>
  );
  const label = t("memberList.title");
  const title = (
    <>
      {label}{" "}
      <span aria-hidden className="ml-1 text-xs tabular-nums text-[var(--color-text-secondary)]">
        {people.length + 1}
      </span>
    </>
  );
  // 窄屏先收起抽屉再打开当前组的邀请面板，避免双层弹窗叠加且不串组。
  const openInvite = () => {
    if (!canInvite) return;
    if (!wide) setSheet(false);
    useModalStore.getState().setGroupConnections(groupId);
  };
  const inviteButton = canInvite ? (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      data-chat-members-invite
      aria-label={t("layout:shared.invite")}
      title={t("layout:shared.invite")}
      className="h-7 shrink-0 gap-1 px-2 text-xs"
      onClick={openInvite}
    >
      <UserPlus aria-hidden size={14} strokeWidth={1.75} />
      <span>{t("layout:shared.inviteAction")}</span>
    </Button>
  ) : null;
  return (
    <>
      {createPortal(
        <IconButton
          type="button"
          variant="ghost"
          size="sm"
          label={label}
          aria-expanded={open}
          aria-haspopup={wide ? undefined : "dialog"}
          className={classNames(
            "shrink-0 max-md:h-11 max-md:w-11",
            open
              ? "bg-[var(--glass-tab-bg)] text-[var(--color-text-primary)]"
              : "text-[var(--color-text-secondary)]",
          )}
          onClick={() => (wide ? setCollapsed(!collapsed) : setSheet(true))}
        >
          <UsersRound aria-hidden size={18} strokeWidth={1.5} />
        </IconButton>,
        header,
      )}
      {wide ? (
        <aside
          aria-label={label}
          inert={!open}
          aria-hidden={!open}
          className={classNames(
            "shrink-0 overflow-hidden transition-[width] duration-200 ease-out motion-reduce:transition-none",
            open ? "w-60" : "w-0",
          )}
        >
          <div className="flex h-full w-60 flex-col border-l border-[var(--glass-border-subtle)]">
            <div className="flex items-center justify-between gap-2 px-4 pb-2 pt-4">
              <h2 className="min-w-0 truncate text-sm font-semibold">{title}</h2>
              {inviteButton}
            </div>
            {list}
          </div>
        </aside>
      ) : (
        <Dialog open={sheet} onOpenChange={setSheet}>
          <DialogSheetContent
            className="chat-members-sheet w-[min(88vw,20rem)] p-0 sm:w-80"
            onCloseAutoFocus={(e) => {
              if (choosing.current) {
                e.preventDefault();
                choosing.current = false;
                composer.current?.focus();
              }
            }}
          >
            <div className="flex items-center justify-between gap-2 py-4 pl-4 pr-20">
              <DialogTitle className="min-w-0 truncate text-base">{title}</DialogTitle>
              {inviteButton}
            </div>
            {list}
          </DialogSheetContent>
        </Dialog>
      )}
    </>
  );
}
