import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import { createPortal } from "react-dom";
import { Check, Crown, UserPlus, UsersRound } from "lucide-react";
import { useTranslation } from "react-i18next";
import { AvatarPresenceFrame } from "../../components/AvatarPresenceFrame";
import { Button } from "../../components/ui/button";
import { Dialog, DialogSheetContent, DialogTitle } from "../../components/ui/dialog";
import { IconButton } from "../../components/ui/icon-button";
import { SharedAgentAvatar } from "../../features/sharedGroups/SharedAgentAvatar";
import { useChatObscuringView } from "../../hooks/useChatObscuringView";
import { useMediaQuery } from "../../hooks/useMediaQuery";
import { useComposerStore, useGroupStore, useModalStore, useUIStore } from "../../stores";
import type { Actor, ActorAvatarBadge, SharedAgentPresenceState } from "../../types";
import { classNames } from "../../utils/classNames";
import { fetchGroup } from "../../services/api/groups";
import "./chatMembers.css";

const OPEN_POLL_INTERVAL_MS = 5_000;
const CLOSED_POLL_INTERVAL_MS = 15_000;

type Props = {
  groupId: string;
  actors: Actor[];
  header: HTMLElement;
  compact: boolean;
  canSelect: boolean;
  selected: string[];
  composer: RefObject<HTMLTextAreaElement | null>;
  onSelect?: (id: string) => void;
};

type Entry = {
  id: string;
  title?: string | null;
  enabled?: boolean;
  runtime?: string | null;
  avatar_url?: string | null;
  avatar_badge?: ActorAvatarBadge | null;
};

type AgentTaskProgress = { taskId?: string; focus?: string };

function normalizePresenceState(raw: unknown): SharedAgentPresenceState | undefined {
  const value = String(raw || "")
    .trim()
    .toLowerCase();
  if (
    value === "free" ||
    value === "working" ||
    value === "blocked" ||
    value === "stopped" ||
    value === "unknown"
  ) {
    return value;
  }
  return undefined;
}

function normalizeAgentStatesMap(
  raw: Record<string, SharedAgentPresenceState> | undefined,
): Record<string, SharedAgentPresenceState> | null {
  if (!raw || typeof raw !== "object") return null;
  const normalized: Record<string, SharedAgentPresenceState> = {};
  for (const [id, value] of Object.entries(raw)) {
    const state = normalizePresenceState(value);
    if (state) normalized[id] = state;
  }
  return normalized;
}

function agentStatesEqual(
  left: Record<string, SharedAgentPresenceState>,
  right: Record<string, SharedAgentPresenceState>,
): boolean {
  const leftKeys = Object.keys(left);
  const rightKeys = Object.keys(right);
  if (leftKeys.length !== rightKeys.length) return false;
  for (const key of leftKeys) {
    if (left[key] !== right[key]) return false;
  }
  return true;
}

/**
 * 优先按本机 SSE 实时 Actor 状态推导工作进度（与后端 working_state::readiness 保持一致），
 * 缺失或尚在启动过渡态时回退到 group_show 返回的 agent_states。
 */
function resolveLocalActorPresence(
  actor: Actor,
  fallback?: SharedAgentPresenceState,
): SharedAgentPresenceState | undefined {
  if (actor.enabled === false || actor.running === false) return "stopped";
  const ws = String(actor.effective_working_state || "")
    .trim()
    .toLowerCase();
  const terminalState = String(actor.terminal_program_status?.state || "")
    .trim()
    .toLowerCase();
  if (actor.fallback_switching === true || ws === "working" || terminalState === "working") {
    return "working";
  }
  if (
    actor.runtime_confirmation_required === true ||
    actor.runtime_confirmation_paused === true ||
    terminalState === "blocked" ||
    ws === "stuck" ||
    ws === "error"
  ) {
    return "blocked";
  }
  if (ws === "stopped") return "stopped";
  if (ws === "idle" || terminalState === "idle" || terminalState === "done") return "free";
  return fallback;
}

export function ChatMembers({
  groupId,
  actors,
  header,
  compact,
  canSelect,
  selected,
  composer,
  onSelect,
}: Props) {
  const { t } = useTranslation(["chat", "layout"]);
  const groupLoaded = useGroupStore((s) => s.groupDoc?.group_id === groupId);
  const shared = useGroupStore((s) =>
    s.groupDoc?.group_id === groupId ? s.groupDoc.shared_group : undefined,
  );
  const groupContext = useGroupStore((s) =>
    s.selectedGroupId === groupId && s.groupDoc?.group_id === groupId ? s.groupContext : null,
  );
  // 仅非只读管理员群主可见邀请入口，与 GroupConnectionsControl 权限保持一致。
  const canManageConnections = useUIStore((s) => s.isWebAdmin === true && !s.webReadOnly);
  const wide = useMediaQuery("(min-width: 1100px)") && !compact;
  const [collapsed, setCollapsed] = useState(false);
  const [sheet, setSheet] = useState(false);
  const [agentStatesSnap, setAgentStatesSnap] = useState<{
    groupId: string;
    states: Record<string, SharedAgentPresenceState>;
  }>({ groupId, states: {} });
  const choosing = useRef(false);
  const available = !!shared && !shared.read_only;
  const canInvite = available && shared.owner === true && canManageConnections;
  const open = available && (wide ? !collapsed : sheet);
  const agentStates = agentStatesSnap.groupId === groupId ? agentStatesSnap.states : {};

  const taskProgressByAgentId = useMemo(() => {
    const map = new Map<string, AgentTaskProgress>();
    for (const item of groupContext?.agent_states ?? []) {
      const id = String(item?.id || "").trim();
      if (!id) continue;
      const taskId = String(item?.hot?.active_task_id || "").trim() || undefined;
      const focus = String(item?.hot?.focus || "").trim() || undefined;
      if (taskId || focus) map.set(id, { taskId, focus });
    }
    return map;
  }, [groupContext]);

  useChatObscuringView(!wide && open);
  useEffect(() => {
    if (wide || !available) setSheet(false);
  }, [wide, available]);
  // People can join or leave without sending a message or an agent card, and remote peers
  // publish live agent presence via group_show. Poll faster only while the panel is visible.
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
        current.groupDoc?.group_id !== groupId
      )
        return;
      const nextStates = normalizeAgentStatesMap(result.result.agent_states);
      if (nextStates) {
        setAgentStatesSnap((prev) =>
          prev.groupId === groupId && agentStatesEqual(prev.states, nextStates)
            ? prev
            : { groupId, states: nextStates },
        );
      }
      if (current.groupDoc?.shared_group !== before.shared_group) return;
      const next = result.result.group.shared_group;
      if (JSON.stringify(next) !== JSON.stringify(before.shared_group)) {
        current.setGroupDoc({ ...current.groupDoc, shared_group: next });
      }
    };
    if (open) void refresh();
    const timer = window.setInterval(
      refresh,
      open ? OPEN_POLL_INTERVAL_MS : CLOSED_POLL_INTERVAL_MS,
    );
    const onVisibilityChange = () => {
      if (open && !document.hidden) void refresh();
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibilityChange);
      controller.abort();
    };
  }, [available, groupId, open]);
  if (!available) {
    // 普通本地工作组直接在顶栏透出「邀请成员」一键直达入口，消除在侧栏三级菜单寻找共享开关的心智成本；
    // 开启共享后自动交棒给下方成员树开关与侧栏邀请按钮，顶栏不重复占位。
    if (!groupLoaded || shared || !canManageConnections) return null;
    const inviteLabel = t("layout:shared.invite");
    return createPortal(
      <IconButton
        type="button"
        variant="ghost"
        size="sm"
        data-chat-header-invite
        label={inviteLabel}
        className="shrink-0 text-[var(--color-text-secondary)] max-md:h-11 max-md:w-11"
        onClick={() => useModalStore.getState().setGroupConnections(groupId)}
      >
        <UserPlus aria-hidden size={18} strokeWidth={1.5} />
      </IconButton>,
      header,
    );
  }

  function choose(id: string) {
    const state = useComposerStore.getState();
    if (
      !canSelect ||
      state.activeGroupId !== groupId ||
      state.replyTarget ||
      (state.destGroupId && state.destGroupId !== groupId)
    )
      return;
    if (onSelect) onSelect(id);
    else state.setToText(id);
    if (wide) {
      composer.current?.focus();
      requestAnimationFrame(() => composer.current?.focus());
    } else {
      choosing.current = true;
      setSheet(false);
    }
  }

  function presenceForEntry(
    entry: Entry,
    localActor?: Actor,
  ): SharedAgentPresenceState | undefined {
    const fallback = normalizePresenceState(agentStates[entry.id]);
    if (localActor) return resolveLocalActorPresence(localActor, fallback);
    if (entry.enabled === false) return "stopped";
    return fallback;
  }

  function statusTextFor(state: SharedAgentPresenceState | undefined): string {
    if (state === "working") return t("memberList.status.working", { defaultValue: "Working" });
    if (state === "blocked") return t("memberList.status.blocked", { defaultValue: "Needs you" });
    if (state === "free") return t("memberList.status.free", { defaultValue: "Idle" });
    if (state === "stopped") return t("memberList.status.stopped", { defaultValue: "Stopped" });
    return "";
  }

  const rowClass =
    "flex w-full min-w-0 items-center gap-2 rounded-lg px-2 py-1.5 text-left text-sm pointer-coarse:min-h-11";
  function row(entry: Entry, person?: { owner?: boolean; self?: boolean }, localActor?: Actor) {
    const label = entry.title?.trim() || entry.id;
    const active = !person && selected.includes(entry.id);
    const selectable = !person && canSelect && entry.enabled !== false;
    const isDisabled = !person && entry.enabled === false;
    const presence = person ? undefined : presenceForEntry(entry, localActor);
    const isWorking = !isDisabled && presence === "working";
    const isBlocked = !isDisabled && presence === "blocked";
    const isStopped = !isDisabled && presence === "stopped";
    const taskProgress = isWorking || isBlocked ? taskProgressByAgentId.get(entry.id) : undefined;
    const statusLabel = isDisabled ? t("memberList.disabled") : statusTextFor(presence);
    const inlineStatusText = isDisabled
      ? ""
      : isWorking
        ? (taskProgress?.taskId ?? "")
        : isBlocked || isStopped
          ? statusLabel
          : "";
    const statusDetail = [statusLabel, taskProgress?.taskId, taskProgress?.focus]
      .filter((part, index, list) => Boolean(part) && list.indexOf(part) === index)
      .join(" · ");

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
          <AvatarPresenceFrame
            tone={isBlocked ? "attention" : isWorking ? "working" : null}
            sizeClassName="h-[1.625rem] w-[1.625rem]"
            ringDataAttrs={
              isBlocked || isWorking
                ? { "data-agent-presence-ring": isBlocked ? "blocked" : "working" }
                : undefined
            }
          >
            <SharedAgentAvatar
              runtime={entry.runtime}
              avatarUrl={entry.avatar_url}
              avatarBadge={entry.avatar_badge}
              title={label}
              disabled={isDisabled || isStopped}
              sizeClassName="h-5 w-5"
              botSize={15}
              botStrokeWidth={1.6}
            />
          </AvatarPresenceFrame>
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
        {isDisabled && <span className="shrink-0 text-xs">{t("memberList.disabled")}</span>}
        {inlineStatusText ? (
          <span
            data-agent-status-label={presence}
            className={classNames(
              "max-w-[4.75rem] shrink-0 truncate text-[11px] leading-none",
              isWorking &&
                (taskProgress?.taskId
                  ? "font-mono tabular-nums text-emerald-700/90 dark:text-emerald-300/90"
                  : "text-emerald-700/85 dark:text-emerald-300/85"),
              isBlocked && "text-amber-700/90 dark:text-amber-300/90",
              isStopped && "text-[var(--color-text-tertiary)]",
            )}
          >
            {inlineStatusText}
          </span>
        ) : null}
        {active && <Check aria-hidden size={15} className="shrink-0" />}
      </>
    );
    const identityTitle = label === entry.id ? entry.id : label + " · " + entry.id;
    const fullTitle = statusDetail ? `${identityTitle} · ${statusDetail}` : identityTitle;
    const ariaLabel = !person && statusDetail ? `${label} · ${statusDetail}` : undefined;
    return selectable ? (
      <button
        key={entry.id}
        type="button"
        data-agent-presence={presence}
        title={
          statusDetail
            ? `${t("memberList.select", { name: identityTitle })} · ${statusDetail}`
            : t("memberList.select", { name: identityTitle })
        }
        aria-label={ariaLabel}
        className={classNames(
          rowClass,
          "hover:bg-[var(--glass-tab-bg-hover)]",
          active && "bg-[var(--glass-accent-bg)]",
          isStopped && "text-[var(--color-text-secondary)]",
        )}
        aria-pressed={active}
        onClick={() => choose(entry.id)}
      >
        {content}
      </button>
    ) : (
      <div
        key={entry.id}
        data-agent-presence={person ? undefined : presence}
        title={fullTitle}
        aria-label={ariaLabel}
        className={classNames(
          rowClass,
          (isDisabled || isStopped) && "text-[var(--color-text-secondary)]",
        )}
      >
        {content}
      </div>
    );
  }

  const people = (shared.people ?? []).filter((p) => !p.removed && p.handle !== shared.handle);
  let workingCount = 0;
  let blockedCount = 0;
  for (const person of people) {
    for (const agent of shared.agents?.filter((a) => a.handle === person.handle) ?? []) {
      if (agent.enabled === false) continue;
      const state = presenceForEntry(agent);
      if (state === "working") workingCount += 1;
      else if (state === "blocked") blockedCount += 1;
    }
  }
  for (const actor of actors) {
    if (actor.enabled === false) continue;
    const state = presenceForEntry(actor, actor);
    if (state === "working") workingCount += 1;
    else if (state === "blocked") blockedCount += 1;
  }
  const collapsedActivityTone =
    !open && blockedCount > 0 ? "blocked" : !open && workingCount > 0 ? "working" : null;

  const list = (
    <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-2 pb-4 text-[var(--color-text-primary)]">
      {people.map((person) => {
        const agents = shared.agents?.filter((a) => a.handle === person.handle) ?? [];
        return (
          <section key={person.handle} className="mb-3">
            {row({ id: person.handle, title: person.name }, person)}
            {agents.length > 0 && (
              <div className="ml-5 space-y-0.5 border-l border-[var(--glass-border-subtle)] pl-1">
                {agents.map((a) => row(a))}
              </div>
            )}
          </section>
        );
      })}
      {row({ id: shared.handle }, { self: true, owner: shared.owner })}
      {actors.length > 0 && (
        <div className="ml-5 space-y-0.5 border-l border-[var(--glass-border-subtle)] pl-1">
          {actors.map((a) => row(a, undefined, a))}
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
            "relative shrink-0 max-md:h-11 max-md:w-11",
            open
              ? "bg-[var(--glass-tab-bg)] text-[var(--color-text-primary)]"
              : "text-[var(--color-text-secondary)]",
          )}
          onClick={() => (wide ? setCollapsed(!collapsed) : setSheet(true))}
        >
          <UsersRound aria-hidden size={18} strokeWidth={1.5} />
          {collapsedActivityTone ? (
            <span
              aria-hidden="true"
              data-chat-members-activity={collapsedActivityTone}
              className={classNames(
                "pointer-events-none absolute right-1.5 top-1.5 h-1.5 w-1.5 rounded-full ring-[1.5px] ring-[var(--color-bg-primary)]",
                collapsedActivityTone === "blocked"
                  ? "bg-amber-500 dark:bg-amber-400"
                  : "bg-emerald-500 animate-pulse dark:bg-emerald-400",
              )}
            />
          ) : null}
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
          <div className="flex h-full w-60 flex-col border-l border-[var(--color-sidebar-border)] bg-[var(--color-sidebar-bg)]">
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
