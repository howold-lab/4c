import {
  collectSettledActorRepliesForLiveSession,
  isInternalMcpHousekeepingText,
  stripSettledReplyFromStreamBlock,
  stripSilentStreamTokens,
} from "../../components/messageBubble/streamSanitizers";
import {
  cleanWorkToolSummary,
  isInternalReplyToolActivity,
  isPureThinkingActivity,
} from "../../components/messageBubble/workRhythmModel";

export { isInternalMcpHousekeepingText, stripSilentStreamTokens as stripSilentReplyMarkers };
import type {
  Actor,
  ChatMessageData,
  HeadlessPreviewSession,
  HeadlessStreamEvent,
  LedgerEvent,
  StreamingActivity,
} from "../../types";
import type { HeadlessTurnTarget } from "../../services/api/headlessControl";
import { hasManagedRuntimeOutput } from "../../utils/headlessRuntimeSupport";
import { getTerminalProgramReport } from "../../utils/terminalProgramStatus";
import {
  buildHeadlessPreviewRenderGroups,
  buildHeadlessPreviewTimelineEntries,
} from "./headlessPreviewTimeline";
import type { LiveWorkCard } from "./liveWorkCards";

export type InlineToolStep = {
  id: string;
  kind: string;
  summary: string;
  detail: string;
  status: string;
  toolName?: string;
  command?: string;
  filePaths?: string[];
  query?: string;
  rawDetail?: string;
  outputPreview?: string;
  diffAdded?: number;
  diffRemoved?: number;
};

export type InlineDelegationRow = {
  id: string;
  actorId: string;
  actorLabel: string;
  runtime: string;
  status: "dispatched" | "completed";
  summary: string;
  fullText: string;
  ts: string;
};

export type InlineStatusKey =
  | "working"
  | "thinking"
  | "queued"
  | "waiting"
  | "error"
  | "ptyWorking"
  | "ptyPermission"
  | "ptyAuth"
  | "ptyQuestion";

export type InlinePlanStep = { content: string; status: "pending" | "in_progress" | "completed" };

export type InlineLiveActorTurn = {
  actorId: string;
  actorLabel: string;
  runtime: string;
  /** 本回合对应的触发消息 ID，供实时态与落盘后的 WorkRhythmBar 共享展开态键。 */
  turnEventId: string;
  avatarUrl?: string;
  avatarBadge?: Actor["avatar_badge"];
  mode: "structured" | "pty";
  phase: "thinking" | "working" | "queued" | "waiting" | "error";
  startedAtMs: number | null;
  thoughtText: string;
  planSteps: InlinePlanStep[];
  narrativeBlocks: Array<{ id: string; text: string; live: boolean; streamPhase: string }>;
  completedTools: InlineToolStep[];
  activeTool: InlineToolStep | null;
  /** 按真实时间顺序穿插编排的完整步骤序列（包含思考块、已完成与进行中工具），供活体时间线直出。 */
  timelineSteps: InlineToolStep[];
  /** Human-readable live step text when a concrete tool or narrative exists; empty falls back to statusKey via i18n. */
  statusLine: string;
  statusKey: InlineStatusKey;
  canCancel: boolean;
  /** Runtime identity of this row. A pending message or a member ID alone cannot identify a turn. */
  cancelTarget?: HeadlessTurnTarget;
  needsTerminalFallback: boolean;
};

export type InlineLiveTurnModel = {
  turns: InlineLiveActorTurn[];
  delegations: InlineDelegationRow[];
  activeCount: number;
  headline: string;
  activeActorIds: ReadonlySet<string>;
  settledActorIds: ReadonlySet<string>;
};

function parseTsMs(value: string | undefined | null): number | null {
  const raw = String(value || "").trim();
  if (!raw) return null;
  const ms = Date.parse(raw);
  return Number.isFinite(ms) ? ms : null;
}

function oneLine(value: string | undefined | null): string {
  return String(value || "")
    .replace(/\s+/g, " ")
    .trim();
}

function truncateText(value: string, maxChars: number): string {
  const text = oneLine(value);
  if (text.length <= maxChars) return text;
  return `${text.slice(0, Math.max(0, maxChars - 1)).trimEnd()}…`;
}

const OPTIMISTIC_THINKING_WINDOW_MS = 12_000;

function humanizeLiveToolSummary(
  raw: string | undefined,
  translateToolLabel?: (toolKey: string, fallback: string) => string,
  formatFailedTool?: (label: string) => string,
): string {
  const parsed = cleanWorkToolSummary(raw, translateToolLabel);
  if (!parsed.label) return "Working";
  if (parsed.failed) {
    return formatFailedTool ? formatFailedTool(parsed.label) : `Failed: ${parsed.label}`;
  }
  return parsed.label;
}

function formatActivityDetail(activity: StreamingActivity): string {
  const parts: string[] = [];
  if (activity.command) parts.push(oneLine(activity.command));
  if (Array.isArray(activity.file_paths) && activity.file_paths.length > 0) {
    parts.push(activity.file_paths.slice(0, 3).join(", "));
  }
  if (activity.detail) parts.push(oneLine(activity.detail));
  if (activity.query) parts.push(oneLine(activity.query));
  return truncateText(parts.filter(Boolean).join(" · "), 140);
}

function isHumanAuthorId(raw: unknown): boolean {
  const id = String(raw || "")
    .trim()
    .toLowerCase();
  return id === "user" || id === "@user" || id.startsWith("user:");
}

function isActorWorkingStateActive(workingState: string): boolean {
  return workingState === "working" || workingState === "stuck";
}

function resolveActorWorkingState(actor: Actor): string {
  return String(actor.effective_working_state || "")
    .trim()
    .toLowerCase();
}

const MACHINE_WORKING_REASON_PATTERN = /^[a-z0-9_.:/-]+$/i;

/**
 * 提取 PTY 成员面向人类可读的进展摘要，严格过滤 `pty_running_state_unknown`、`working`
 * 等纯内部机器枚举标记，避免把实现细节直接暴露到聊天界面。
 */
function extractReadablePtyReason(actor: Actor): string {
  const raw = oneLine(actor.effective_working_reason);
  if (!raw) return "";
  if (MACHINE_WORKING_REASON_PATTERN.test(raw)) return "";
  return truncateText(raw, 64);
}

function isActorRunning(actor: Actor): boolean {
  if (typeof actor.running === "boolean") return actor.running;
  return Boolean(actor.enabled);
}

type UserMessageAnchor = { index: number; id: string; tsMs: number | null; to: string[] };

function messageTargetsActor(recipients: readonly string[], actor: Actor): boolean {
  const actorId = String(actor.id || "").trim();
  if (!actorId) return false;
  if (recipients.length === 0) return actor.role === "foreman";
  for (const raw of recipients) {
    const token = raw.trim();
    if (!token) continue;
    const normalized = token.replace(/^@/, "").toLowerCase();
    if (normalized === "all") return true;
    if (normalized === "foreman") {
      if (actor.role === "foreman") return true;
      continue;
    }
    if (normalized === "peers") {
      if (actor.role !== "foreman") return true;
      continue;
    }
    if (token === actorId || normalized === actorId.toLowerCase()) return true;
  }
  return false;
}

function findLastUserMessage(messages: LedgerEvent[]): UserMessageAnchor {
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const ev = messages[i];
    if (String(ev.kind || "") === "chat.message" && isHumanAuthorId(ev.by)) {
      const data = ev.data as ChatMessageData | undefined;
      const to = Array.isArray(data?.to)
        ? data.to.map((item) => String(item || "").trim()).filter(Boolean)
        : [];
      return { index: i, id: String(ev.id || "").trim(), tsMs: parseTsMs(ev.ts), to };
    }
  }
  return { index: -1, id: "", tsMs: null, to: [] };
}

/** 查找最近一条明确发给该成员（含 @all / @foreman / @peers）的用户消息，避免给其他成员发消息误截断本成员活跃进度。 */
function findLastUserMessageForActor(messages: LedgerEvent[], actor: Actor): UserMessageAnchor {
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const ev = messages[i];
    if (String(ev.kind || "") === "chat.message" && isHumanAuthorId(ev.by)) {
      const data = ev.data as ChatMessageData | undefined;
      const to = Array.isArray(data?.to)
        ? data.to.map((item) => String(item || "").trim()).filter(Boolean)
        : [];
      if (messageTargetsActor(to, actor)) {
        return { index: i, id: String(ev.id || "").trim(), tsMs: parseTsMs(ev.ts), to };
      }
    }
  }
  return { index: -1, id: "", tsMs: null, to: [] };
}

function hasFailedDeliveryFor(messages: LedgerEvent[], sourceEventId: string): boolean {
  if (!sourceEventId) return false;
  let latestState = "";
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const ev = messages[i];
    if (String(ev.kind || "") !== "runtime.delivery") continue;
    const data = ev.data as Record<string, unknown> | undefined;
    if (String(data?.source_event_id || "").trim() !== sourceEventId) continue;
    latestState = String(data?.state || "")
      .trim()
      .toLowerCase();
    break;
  }
  return latestState === "failed";
}

function pickOptimisticTargetActor(actors: Actor[], recipients: string[]): Actor | null {
  const runningActors = actors.filter(
    (actor) =>
      !actor.internal_kind &&
      actor.enabled !== false &&
      isActorRunning(actor) &&
      resolveActorWorkingState(actor) !== "stopped",
  );
  if (runningActors.length === 0) return null;
  for (const token of recipients) {
    const id = token.replace(/^@/, "").trim();
    if (!id || id === "all" || id === "peers") continue;
    if (id === "foreman") {
      const foreman = runningActors.find((actor) => actor.role === "foreman");
      if (foreman) return foreman;
      continue;
    }
    const matched = runningActors.find((actor) => actor.id === id);
    if (matched) return matched;
  }
  return runningActors.find((actor) => actor.role === "foreman") ?? runningActors[0];
}

type FinalizedUserReply = { text: string; tsMs: number | null; eventId: string };

/**
 * Returns each actor's latest finalized chat.message addressed to the user (or replying
 * to the latest user message) after `afterIndex`. Internal foreman->peer delegations
 * (`to: ["peer-id"]`) do NOT count as a finalized user reply.
 */
function getFinalizedUserRepliesAfter(
  messages: LedgerEvent[],
  lastUser: { index: number; id: string; tsMs: number | null },
  actorById: Map<string, Actor>,
): Map<string, FinalizedUserReply> {
  const latest = new Map<string, FinalizedUserReply>();
  if (lastUser.index < 0) return latest;
  for (let i = lastUser.index + 1; i < messages.length; i += 1) {
    const ev = messages[i];
    if (String(ev.kind || "") !== "chat.message") continue;
    if (ev._streaming) continue;
    const by = String(ev.by || "").trim();
    if (!by || isHumanAuthorId(by) || by === "system") continue;
    const data = ev.data as ChatMessageData | undefined;
    const text = oneLine(data?.text);
    if (!text) continue;
    const recipients = Array.isArray(data?.to)
      ? data.to.map((item) => String(item || "").trim()).filter(Boolean)
      : [];
    const replyTo = String(data?.reply_to || "").trim();
    const onlyPeerTargets =
      recipients.length > 0 &&
      !recipients.some((target) => isHumanAuthorId(target) || target === "@all") &&
      recipients.every((target) => actorById.has(target));
    if (onlyPeerTargets && replyTo !== lastUser.id) continue;

    latest.set(by, { text, tsMs: parseTsMs(ev.ts), eventId: String(ev.id || "").trim() });
  }
  return latest;
}

// The initial turn.started can arrive before any text or tool output. Reuse the
// matching event, never the latest generation fetched later at click time.
export function activeTurnStreams(
  actors: readonly Actor[],
  events?: Record<string, HeadlessStreamEvent[]>,
): Record<string, string> {
  const streams: Record<string, string> = Object.create(null);
  if (!events) return streams;
  for (const actor of actors) {
    const id = actor.effective_active_task_id?.trim();
    const history = events[actor.id];
    if (!id || !history) continue;
    for (let i = history.length - 1; i >= 0; i--) {
      const event = history[i];
      if (event.data?.turn_id !== id) continue;
      const stream = event.data.stream_id;
      if (
        typeof stream === "string" &&
        (stream.endsWith(`:${id}`) || stream.endsWith(`:${id}:thinking`))
      ) {
        streams[actor.id] = stream;
      }
      break;
    }
  }
  return streams;
}

function turnTarget(
  stream: string | undefined,
  activeId: string | null | undefined,
): HeadlessTurnTarget | undefined {
  if (typeof stream !== "string" || stream.startsWith("pending:")) return;
  const separator = stream.indexOf(":");
  if (separator < 1) return;
  const raw = stream.slice(separator + 1);
  const turnId = raw === activeId ? raw : raw.replace(/:thinking$/, "");
  if (!turnId || (activeId && turnId !== activeId)) return;
  return { generation: stream.slice(0, separator), turnId };
}

// A follow-up can join an existing turn. Its queued placeholder has a newer
// message ID but doesn't own the running turn's output.
function runningPreview(actor: Actor, sessions: HeadlessPreviewSession[] = []) {
  const turnId = actor.effective_active_task_id?.trim();
  const live = sessions.filter((session) => {
    if (session.actorId !== actor.id || session.phase !== "streaming") return false;
    const stream = session.currentStreamId.replace(/:thinking$/, "");
    if (turnId && stream !== turnId && !stream.endsWith(`:${turnId}`)) return false;
    return (
      session.latestText.trim() ||
      session.transcriptBlocks.some((block) => block.text.trim()) ||
      session.activities.some((activity) => activity.kind !== "queued" && activity.summary.trim())
    );
  });
  return live.length === 1 ? live[0] : undefined;
}

/** With no live turn, keep older previews out of a newly sent message. */
function selectCurrentTurnPreviewSessions(
  sessions: HeadlessPreviewSession[] | undefined,
  turnUser: { index: number; id: string; tsMs: number | null },
): HeadlessPreviewSession[] {
  if (!Array.isArray(sessions) || sessions.length === 0) return [];
  if (turnUser.index < 0) {
    const liveOnly = sessions.filter((session) => {
      const phase = String(session.phase || "").toLowerCase();
      return phase === "streaming" || phase === "pending";
    });
    return liveOnly.length > 0 ? liveOnly : sessions.slice(-1);
  }

  // 1. Exact pendingEventId match for this actor's latest user message.
  if (turnUser.id) {
    const exact = sessions.filter(
      (session) => String(session.pendingEventId || "").trim() === turnUser.id,
    );
    if (exact.length > 0) return exact;
  }

  // 2. Otherwise keep only sessions updated at or after this actor's latest user message
  //    (with a small 1.5s clock jitter allowance), so a previous turn never bleeds into a new turn.
  if (turnUser.tsMs !== null) {
    const cutoff = turnUser.tsMs - 1500;
    return sessions.filter((session) => {
      const ts = parseTsMs(session.updatedAt);
      return ts !== null && ts >= cutoff;
    });
  }

  return sessions.filter((session) => {
    const phase = String(session.phase || "").toLowerCase();
    return phase === "streaming" || phase === "pending";
  });
}

function buildDelegations(
  messages: LedgerEvent[],
  afterIndex: number,
  actorById: Map<string, Actor>,
): InlineDelegationRow[] {
  if (afterIndex < 0) return [];
  const rowsByActor = new Map<string, InlineDelegationRow>();
  const order: string[] = [];

  for (let i = afterIndex + 1; i < messages.length; i += 1) {
    const ev = messages[i];
    if (String(ev.kind || "") !== "chat.message") continue;
    if (ev._streaming) continue;
    const by = String(ev.by || "").trim();
    if (!by || isHumanAuthorId(by) || by === "system") continue;
    const data = ev.data as ChatMessageData | undefined;
    const rawText = String(data?.text || "").trim();
    if (!rawText) continue;
    const recipients = Array.isArray(data?.to)
      ? data.to.map((item) => String(item || "").trim()).filter(Boolean)
      : [];

    const senderActor = actorById.get(by);
    const targetedPeers = recipients.filter(
      (target) =>
        !isHumanAuthorId(target) &&
        !target.startsWith("@") &&
        target !== by &&
        actorById.has(target),
    );

    if (targetedPeers.length > 0 && senderActor?.role === "foreman") {
      for (const peerId of targetedPeers) {
        const peer = actorById.get(peerId);
        if (!peer) continue;
        if (!rowsByActor.has(peerId)) order.push(peerId);
        rowsByActor.set(peerId, {
          id: `${ev.id}:${peerId}`,
          actorId: peerId,
          actorLabel: String(peer.title || peerId),
          runtime: String(peer.runtime || "custom"),
          status: "dispatched",
          summary: truncateText(rawText, 96),
          fullText: rawText,
          ts: String(ev.ts || ""),
        });
      }
      continue;
    }

    // Peer replied back to foreman or group after being dispatched in this turn.
    if (rowsByActor.has(by) && !recipients.some((target) => isHumanAuthorId(target))) {
      const existing = rowsByActor.get(by)!;
      rowsByActor.set(by, {
        ...existing,
        id: `${ev.id}:${by}:done`,
        status: "completed",
        summary: truncateText(rawText, 96),
        fullText: rawText,
        ts: String(ev.ts || ""),
      });
    }
  }

  return order.map((id) => rowsByActor.get(id)!).filter(Boolean);
}

export function buildInlineLiveTurnModel(args: {
  actors: Actor[];
  liveWorkCards: LiveWorkCard[];
  activeStreams?: Readonly<Record<string, string>>;
  messages: LedgerEvent[];
  nowMs?: number;
  /** Whether the Group itself is running and not paused/stopped (defaults to true). */
  groupRunning?: boolean;
  /** Latest user message ID explicitly stopped by the user; suppresses optimistic thinking lock. */
  stoppedUserMessageId?: string | null;
  /** 按成员维度隔离的停止状态（actorId -> 已停止的 user message ID），避免 1v1 Tab 停止影响同群其他成员。 */
  stoppedUserMessageByActorId?: Readonly<Record<string, string>>;
  translateToolLabel?: (toolKey: string, fallback: string) => string;
  formatFailedTool?: (label: string) => string;
}): InlineLiveTurnModel {
  const actors = Array.isArray(args.actors) ? args.actors : [];
  const cards = Array.isArray(args.liveWorkCards) ? args.liveWorkCards : [];
  const messages = Array.isArray(args.messages) ? args.messages : [];
  const nowMs =
    typeof args.nowMs === "number" && Number.isFinite(args.nowMs) ? args.nowMs : Date.now();
  const groupRunning = args.groupRunning !== false;
  const stoppedUserMessageId = String(args.stoppedUserMessageId || "").trim();
  const stoppedUserMessageByActorId = args.stoppedUserMessageByActorId;

  const actorById = new Map<string, Actor>();
  for (const actor of actors) {
    const id = String(actor?.id || "").trim();
    if (id) actorById.set(id, actor);
  }
  const cardByActorId = new Map<string, LiveWorkCard>();
  for (const card of cards) {
    const id = String(card?.actorId || "").trim();
    if (id) cardByActorId.set(id, card);
  }

  const lastUser = findLastUserMessage(messages);
  const isTurnStoppedForActor = (actorId: string, anchorId = lastUser.id): boolean => {
    if (!anchorId && !lastUser.id) return false;
    if (
      stoppedUserMessageId &&
      (stoppedUserMessageId === anchorId || stoppedUserMessageId === lastUser.id)
    ) {
      return true;
    }
    const perActor = String(stoppedUserMessageByActorId?.[actorId] || "").trim();
    return Boolean(perActor && (perActor === anchorId || perActor === lastUser.id));
  };
  const finalizedReplies = getFinalizedUserRepliesAfter(messages, lastUser, actorById);
  const turns: InlineLiveActorTurn[] = [];
  const settledActorIds = new Set<string>();

  for (const actor of actors) {
    const actorId = String(actor?.id || "").trim();
    if (!actorId || actor.internal_kind) continue;

    const actorLabel = String(actor.title || actorId);
    const runtime = String(actor.runtime || "custom").trim() || "custom";
    const workingState = resolveActorWorkingState(actor);
    const running = isActorRunning(actor);
    const managed = hasManagedRuntimeOutput(actor);
    const card = cardByActorId.get(actorId);
    const actorLastUser = findLastUserMessageForActor(messages, actor);
    const effectiveTurnUser = actorLastUser.index >= 0 ? actorLastUser : lastUser;
    const actorFinalizedReplies =
      actorLastUser.index >= 0 && actorLastUser.id !== lastUser.id
        ? getFinalizedUserRepliesAfter(messages, actorLastUser, actorById)
        : finalizedReplies;
    const finalizedReply = actorFinalizedReplies.get(actorId);

    if (managed) {
      const cardActive = card?.phase === "streaming" || card?.phase === "pending";
      const actorActive = running && workingState === "working";
      const live = actorActive ? runningPreview(actor, card?.previewSessions) : undefined;
      const stream =
        live?.currentStreamId || (card?.phase === "streaming" ? card.streamId : undefined);
      const cancelTarget = running
        ? turnTarget(
            stream || (actorActive ? args.activeStreams?.[actorId] : undefined),
            actor.effective_active_task_id,
          )
        : undefined;
      if (!cancelTarget && isTurnStoppedForActor(actorId, effectiveTurnUser.id)) {
        settledActorIds.add(actorId);
        continue;
      }
      if (!cardActive && !actorActive) {
        if (finalizedReply) {
          settledActorIds.add(actorId);
        }
        continue;
      }

      // 按发给当前成员的最新 user 消息界定回合范围；若该成员是受队友委派在工作（无直接发给它的
      // user 消息，actorLastUser.index < 0）且正在流式输出，则不被发给其他成员的新消息截断。
      const sessionAnchor =
        actorLastUser.index >= 0 ? actorLastUser : { index: -1, id: "", tsMs: null };
      const scopedSessions = live
        ? [live]
        : selectCurrentTurnPreviewSessions(card?.previewSessions, sessionAnchor);
      const cardUpdatedMs = parseTsMs(card?.updatedAt);
      const cardMatchesCurrentTurn =
        scopedSessions.length > 0 ||
        actorLastUser.index < 0 ||
        (actorLastUser.id !== "" && card?.pendingEventId === actorLastUser.id) ||
        (cardUpdatedMs !== null &&
          actorLastUser.tsMs !== null &&
          cardUpdatedMs >= actorLastUser.tsMs - 1500);

      const entries =
        card && cardMatchesCurrentTurn
          ? buildHeadlessPreviewTimelineEntries({
              previewSessions: scopedSessions.length > 0 ? scopedSessions : undefined,
              fallbackText: scopedSessions.length > 0 ? undefined : card.text,
              fallbackActivities: scopedSessions.length > 0 ? undefined : card.activities,
              fallbackUpdatedAt: card.updatedAt,
              fallbackPendingEventId: card.pendingEventId,
              fallbackStreamId: card.streamId,
              fallbackStreamPhase: card.streamPhase,
              fallbackPhase: card.phase,
            })
          : [];
      const renderGroups = buildHeadlessPreviewRenderGroups(entries);

      const narrativeBlocks: InlineLiveActorTurn["narrativeBlocks"] = [];
      const thoughtParts: string[] = [];
      let planSteps: InlinePlanStep[] = [];
      const completedTools: InlineToolStep[] = [];
      let activeTool: InlineToolStep | null = null;
      const timelineSteps: InlineToolStep[] = [];
      let latestActiveToolTsMs: number | null = null;
      // A grouped tool row is dated by its last step. Time the turn from its first event.
      const earliestTsMs = parseTsMs(entries.find((entry) => entry.ts)?.ts);
      const settledActorReplies = collectSettledActorRepliesForLiveSession({
        messages,
        actorId,
        actorById,
        effectiveTurnUserIndex: effectiveTurnUser.index,
        sessionPendingEventId: String(live?.pendingEventId || card?.pendingEventId || "").trim(),
        earliestSessionTsMs: earliestTsMs,
      });

      // Identify the last activity group containing real (non-internal) tool steps so any
      // pre-tool prose can be folded into completed steps rather than stacked above the final
      // streaming answer (matching the backend's post-tool final segment bridge).
      let lastRealToolGroupIdx = -1;
      for (let gIdx = 0; gIdx < renderGroups.length; gIdx += 1) {
        const g = renderGroups[gIdx];
        if (
          g.kind !== "message" &&
          g.entries.some(
            (e) =>
              e.activity.kind !== "plan" &&
              e.activity.kind !== "queued" &&
              !isInternalReplyToolActivity(e.activity),
          )
        ) {
          lastRealToolGroupIdx = gIdx;
        }
      }

      for (let gIdx = 0; gIdx < renderGroups.length; gIdx += 1) {
        const group = renderGroups[gIdx];
        if (group.kind === "message") {
          const phaseNorm = String(group.entry.streamPhase || "").toLowerCase();
          const isThinkingPhase = phaseNorm === "thinking" || phaseNorm === "reasoning";
          const text = isThinkingPhase
            ? stripSilentStreamTokens(group.entry.text)
            : stripSettledReplyFromStreamBlock(group.entry.text, settledActorReplies);
          if (!text) continue;
          if (isInternalMcpHousekeepingText(text)) continue;
          if (isThinkingPhase) {
            thoughtParts.push(text);
            timelineSteps.push({
              id: `thinking:${group.id}`,
              kind: "thinking",
              summary: truncateText(text, 92),
              detail: "",
              rawDetail: text,
              status: group.live ? "running" : "completed",
            });
            continue;
          }
          // Pre-tool commentary belongs to the step trace, keeping the live main block aligned
          // 1:1 with the final bridged bubble for a zero-jump settle.
          if (lastRealToolGroupIdx > gIdx) {
            const commentaryStep: InlineToolStep = {
              id: `commentary:${group.id}`,
              kind: "commentary",
              summary: truncateText(text, 92),
              detail: "",
              status: "completed",
            };
            completedTools.push(commentaryStep);
            timelineSteps.push(commentaryStep);
            continue;
          }
          // Skip exact duplicate of finalized ledger message, or post-reply final_answer chatter.
          if (finalizedReply) {
            if (oneLine(text) === finalizedReply.text) continue;
            if (phaseNorm === "final_answer") continue;
          }
          narrativeBlocks.push({
            id: group.id,
            text,
            live: group.live,
            streamPhase: group.entry.streamPhase,
          });
        } else {
          for (const entry of group.entries) {
            const act = entry.activity;
            if (
              act.kind === "plan" &&
              Array.isArray(act.plan_entries) &&
              act.plan_entries.length > 0
            ) {
              planSteps = act.plan_entries.map((item) => ({
                content: oneLine(item.content),
                status:
                  item.status === "completed"
                    ? "completed"
                    : item.status === "in_progress"
                      ? "in_progress"
                      : "pending",
              }));
              continue;
            }
            if (act.kind === "queued" || isInternalReplyToolActivity(act)) continue;
            const actTsMs = parseTsMs(act.ts || group.ts);
            const rawStatus = String(act.status || (entry.live ? "running" : "completed"))
              .trim()
              .toLowerCase();
            if (isPureThinkingActivity(act)) {
              const thoughtBody = String(act.detail || act.summary || "").trim();
              if (thoughtBody) {
                const alreadyCaptured = thoughtParts.some(
                  (prev) => prev === thoughtBody || prev.includes(thoughtBody),
                );
                if (!alreadyCaptured) {
                  thoughtParts.push(thoughtBody);
                  timelineSteps.push({
                    id: entry.id,
                    kind: "thinking",
                    summary: truncateText(thoughtBody, 92),
                    detail: "",
                    rawDetail: thoughtBody,
                    status: entry.live && rawStatus !== "completed" ? "running" : "completed",
                  });
                }
              }
              continue;
            }
            const isFailed =
              rawStatus === "failed" ||
              rawStatus === "error" ||
              String(act.kind || "")
                .trim()
                .toLowerCase() === "error" ||
              /^failed:/i.test(String(act.summary || "").trim());
            const step: InlineToolStep = {
              id: entry.id,
              kind: String(act.kind || "tool"),
              summary: truncateText(
                humanizeLiveToolSummary(
                  act.summary || act.tool_name || "Working",
                  args.translateToolLabel,
                  args.formatFailedTool,
                ),
                92,
              ),
              detail: formatActivityDetail(act),
              status: isFailed ? "failed" : rawStatus,
              toolName: act.tool_name,
              command: act.command,
              filePaths: act.file_paths,
              query: act.query,
              rawDetail: act.detail,
              outputPreview: act.output_preview,
              diffAdded: act.diff_added,
              diffRemoved: act.diff_removed,
            };
            if (entry.live && step.status !== "completed" && step.status !== "failed") {
              if (activeTool) completedTools.push(activeTool);
              activeTool = step;
              timelineSteps.push({ ...step, status: "running" });
              if (actTsMs !== null) latestActiveToolTsMs = actTsMs;
            } else {
              completedTools.push(step);
              timelineSteps.push(step);
            }
          }
        }
      }

      // A progress message may reach chat between tool calls. The live stream
      // stays visible until the turn ends, even when no tool is running.
      if (finalizedReply && !live) {
        const hasNewToolAfterReply =
          activeTool !== null &&
          latestActiveToolTsMs !== null &&
          finalizedReply.tsMs !== null &&
          latestActiveToolTsMs > finalizedReply.tsMs + 500;
        if (!hasNewToolAfterReply) {
          settledActorIds.add(actorId);
          continue;
        }
      }

      const thoughtText = thoughtParts.join("\n").trim();
      const activePlanStep = planSteps.find((step) => step.status === "in_progress");
      const streamPhase = String(live?.streamPhase || card?.streamPhase || "").toLowerCase();
      const phase: InlineLiveActorTurn["phase"] =
        !live &&
        card?.phase === "pending" &&
        narrativeBlocks.length === 0 &&
        !activeTool &&
        !thoughtText &&
        planSteps.length === 0
          ? "queued"
          : streamPhase === "thinking" ||
              streamPhase === "reasoning" ||
              (Boolean(thoughtText) && narrativeBlocks.length === 0 && !activeTool)
            ? "thinking"
            : "working";

      const startedAtMs =
        earliestTsMs ??
        (effectiveTurnUser.tsMs !== null
          ? Math.max(
              effectiveTurnUser.tsMs,
              parseTsMs(actor.effective_working_updated_at) ?? effectiveTurnUser.tsMs,
            )
          : parseTsMs(actor.effective_working_updated_at));

      const statusKey: InlineStatusKey =
        phase === "queued" ? "queued" : phase === "thinking" ? "thinking" : "working";
      const statusLine = activeTool
        ? activeTool.summary
        : activePlanStep
          ? truncateText(activePlanStep.content, 64)
          : narrativeBlocks.length > 0
            ? truncateText(narrativeBlocks[narrativeBlocks.length - 1].text, 64)
            : thoughtText
              ? truncateText(thoughtText, 64)
              : "";

      turns.push({
        actorId,
        actorLabel,
        runtime,
        turnEventId:
          live?.pendingEventId || String(card?.pendingEventId || "").trim() || effectiveTurnUser.id,
        avatarUrl: String(actor.avatar_url || "").trim() || undefined,
        avatarBadge: actor.avatar_badge,
        mode: "structured",
        phase,
        startedAtMs,
        thoughtText,
        planSteps,
        narrativeBlocks,
        completedTools,
        activeTool,
        timelineSteps,
        statusLine,
        statusKey,
        canCancel: running && (cardActive || workingState === "working"),
        cancelTarget: phase === "queued" ? undefined : cancelTarget,
        needsTerminalFallback: false,
      });
      continue;
    }

    // PTY / unmanaged fallback projection: 仅在真正工作中、异常或终端明确阻塞（权限/登录/提问）时展示，
    // 普通空闲 waiting 不在底部常驻刷屏，也避免把顶栏空闲成员误染成呼吸绿点。
    const terminalReport = getTerminalProgramReport(actor);
    const ptyBusy =
      running &&
      (isActorWorkingStateActive(workingState) ||
        workingState === "error" ||
        terminalReport?.state === "working" ||
        terminalReport?.state === "blocked");
    if (!ptyBusy) continue;
    if (finalizedReply && workingState !== "working") {
      settledActorIds.add(actorId);
      continue;
    }

    const ptyPhase: InlineLiveActorTurn["phase"] =
      workingState === "error"
        ? "error"
        : terminalReport?.state === "blocked"
          ? "waiting"
          : "working";

    const statusKey: InlineStatusKey =
      terminalReport?.waiting_for === "permission"
        ? "ptyPermission"
        : terminalReport?.waiting_for === "auth"
          ? "ptyAuth"
          : terminalReport?.waiting_for === "question"
            ? "ptyQuestion"
            : ptyPhase === "waiting"
              ? "waiting"
              : ptyPhase === "error"
                ? "error"
                : "ptyWorking";

    turns.push({
      actorId,
      actorLabel,
      runtime,
      turnEventId: lastUser.id,
      avatarUrl: String(actor.avatar_url || "").trim() || undefined,
      avatarBadge: actor.avatar_badge,
      mode: "pty",
      phase: ptyPhase,
      startedAtMs: parseTsMs(actor.effective_working_updated_at) ?? lastUser.tsMs,
      thoughtText: "",
      planSteps: [],
      narrativeBlocks: [],
      completedTools: [],
      activeTool: null,
      timelineSteps: [],
      statusLine: extractReadablePtyReason(actor),
      statusKey,
      canCancel: false,
      needsTerminalFallback: true,
    });
  }

  // 0ms optimistic live turn (Orca-style instant feedback):
  // Bridge the 2-5s delivery/cold-start gap between user pressing Enter and the daemon
  // publishing `effective_working_state="working"`, so the chat area never sits blank.
  if (
    turns.length === 0 &&
    groupRunning &&
    lastUser.index >= 0 &&
    lastUser.tsMs !== null &&
    finalizedReplies.size === 0 &&
    nowMs - lastUser.tsMs >= -5_000 &&
    nowMs - lastUser.tsMs <= OPTIMISTIC_THINKING_WINDOW_MS &&
    !hasFailedDeliveryFor(messages, lastUser.id)
  ) {
    const target = pickOptimisticTargetActor(actors, lastUser.to);
    if (target && !isTurnStoppedForActor(target.id)) {
      const managed = hasManagedRuntimeOutput(target);
      turns.push({
        actorId: target.id,
        actorLabel: String(target.title || target.id),
        runtime: String(target.runtime || "custom").trim() || "custom",
        turnEventId: lastUser.id,
        avatarUrl: String(target.avatar_url || "").trim() || undefined,
        avatarBadge: target.avatar_badge,
        mode: managed ? "structured" : "pty",
        phase: "thinking",
        startedAtMs: lastUser.tsMs,
        thoughtText: "",
        planSteps: [],
        narrativeBlocks: [],
        completedTools: [],
        activeTool: null,
        timelineSteps: [],
        statusLine: "",
        statusKey: "thinking",
        canCancel: managed,
        needsTerminalFallback: !managed,
      });
    }
  }

  // Sort: structured active turns first, foreman ahead of peers, then alphabetical.
  turns.sort((a, b) => {
    if (a.mode !== b.mode) return a.mode === "structured" ? -1 : 1;
    const aForeman = actorById.get(a.actorId)?.role === "foreman" ? 0 : 1;
    const bForeman = actorById.get(b.actorId)?.role === "foreman" ? 0 : 1;
    if (aForeman !== bForeman) return aForeman - bForeman;
    return a.actorLabel.localeCompare(b.actorLabel);
  });

  const delegations = turns.length > 0 ? buildDelegations(messages, lastUser.index, actorById) : [];

  const lead = turns[0];
  const headline = lead
    ? lead.statusLine
      ? `${lead.actorLabel} · ${lead.statusLine}`
      : lead.actorLabel
    : "";
  const activeActorIds = new Set(turns.map((turn) => turn.actorId));

  return {
    turns,
    delegations,
    activeCount: turns.length,
    headline,
    activeActorIds,
    settledActorIds,
  };
}

export function filterInlineLiveTurnModelForMember(
  model: InlineLiveTurnModel,
  memberId: string | null | undefined,
): InlineLiveTurnModel {
  const targetId = String(memberId || "").trim();
  if (!targetId) return model;
  const turns = model.turns.filter((turn) => turn.actorId === targetId);
  const lead = turns[0];
  const headline = lead
    ? lead.statusLine
      ? `${lead.actorLabel} · ${lead.statusLine}`
      : lead.actorLabel
    : "";
  return {
    turns,
    delegations: [],
    activeCount: turns.length,
    headline,
    activeActorIds: new Set(turns.map((turn) => turn.actorId)),
    settledActorIds: model.settledActorIds.has(targetId) ? new Set([targetId]) : new Set(),
  };
}

export function formatElapsedSeconds(startedAtMs: number | null, nowMs: number): string {
  if (startedAtMs === null || !Number.isFinite(startedAtMs)) return "";
  const elapsedSec = Math.max(0, Math.floor((nowMs - startedAtMs) / 1000));
  if (elapsedSec < 60) return `${elapsedSec}s`;
  const mins = Math.floor(elapsedSec / 60);
  const secs = elapsedSec % 60;
  return `${mins}m ${secs}s`;
}

/** 是否已产出实质内容（正文、计划、工具步骤或思考文本）；此类回合直接进入消息流原地承接落盘。 */
export function isDetailedInlineLiveTurn(turn: InlineLiveActorTurn): boolean {
  return (
    turn.narrativeBlocks.length > 0 ||
    turn.planSteps.length > 0 ||
    turn.completedTools.length > 0 ||
    turn.activeTool !== null ||
    Boolean(turn.thoughtText)
  );
}

/**
 * 将实时模型拆分为「消息流内实质回合」与「悬浮贴底纯等待回合」：
 * - 纯等待态（仅处理中/思考中/排队中/PTY 运行中）不撑开消息流高度，彻底消除页面上下抖动；
 * - 一旦产生思考、工具或流式正文立即进入消息流，完成时原地无缝落盘。
 */
export function splitInlineLiveTurnModel(model: InlineLiveTurnModel): {
  streamModel: InlineLiveTurnModel;
  waitingTurns: InlineLiveActorTurn[];
} {
  const streamTurns: InlineLiveActorTurn[] = [];
  const waitingTurns: InlineLiveActorTurn[] = [];
  for (const turn of model.turns) {
    if (isDetailedInlineLiveTurn(turn)) {
      streamTurns.push(turn);
    } else {
      waitingTurns.push(turn);
    }
  }
  const streamModel: InlineLiveTurnModel = {
    turns: streamTurns,
    delegations: model.delegations,
    activeCount: streamTurns.length,
    headline: streamTurns[0]?.actorLabel ?? "",
    activeActorIds: new Set(streamTurns.map((turn) => turn.actorId)),
    settledActorIds: model.settledActorIds,
  };
  return { streamModel, waitingTurns };
}
