import type {
  Actor,
  ChatMessageData,
  HeadlessPreviewSession,
  LedgerEvent,
  StreamingActivity,
} from "../../types";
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

export type InlinePlanStep = {
  content: string;
  status: "pending" | "in_progress" | "completed";
};

export type InlineLiveActorTurn = {
  actorId: string;
  actorLabel: string;
  runtime: string;
  mode: "structured" | "pty";
  phase: "thinking" | "working" | "queued" | "waiting" | "error";
  startedAtMs: number | null;
  thoughtText: string;
  planSteps: InlinePlanStep[];
  narrativeBlocks: Array<{ id: string; text: string; live: boolean; streamPhase: string }>;
  completedTools: InlineToolStep[];
  activeTool: InlineToolStep | null;
  /** Human-readable live step text when a concrete tool or narrative exists; empty falls back to statusKey via i18n. */
  statusLine: string;
  statusKey: InlineStatusKey;
  canCancel: boolean;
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

/**
 * Filters out internal MCP housekeeping summaries that ACP agents print to stdout
 * after calling `cccc_message_reply` / `cccc_message_send` (e.g.
 * "已回复用户消息 `d20b6ab2...`（回复事件 `ed594e...`），告知...").
 */
export function isInternalMcpHousekeepingText(text: string): boolean {
  const trimmed = String(text || "").trim();
  if (!trimmed) return true;
  if (
    /^(?:已通过\s*`?cccc_message_(?:reply|send)`?\s*)?(?:已回复用户消息|已回复消息|已向用户回复|已完成回复|已发送回复|已将.*回复(?:给)?用户)/i.test(
      trimmed,
    )
  ) {
    return true;
  }
  if (
    /^(?:replied to (?:the )?user(?: message)?|sent (?:the )?reply via `?(?:cccc_message_reply|cccc_message_send)`?)/i.test(
      trimmed,
    )
  ) {
    return true;
  }
  // Contains raw 24-32 char hex event id alongside reply/MCP wording.
  if (
    /\b[0-9a-f]{24,32}\b/i.test(trimmed) &&
    /(回复事件|用户消息|cccc_message_reply|cccc_message_send|event_id|reply_to)/i.test(trimmed)
  ) {
    return true;
  }
  return false;
}

const LIVE_CCCC_TOOL_LABELS: Record<string, string> = {
  actor: "查看成员",
  actor_notes: "成员备注",
  agent_state: "更新状态",
  backlog: "更新待办池",
  capability_search: "检索能力",
  capability_use: "加载能力",
  connect: "跨群连接",
  context_get: "读取上下文",
  coordination: "同步协调",
  debug: "诊断状态",
  file: "读取文件",
  file_send: "发送附件",
  group: "工作组信息",
  help: "查阅协议",
  message_deliver: "消息投递",
  message_history: "历史消息",
  presentation: "更新看板",
  repo: "代码仓库",
  runtime_list: "运行时检测",
  task: "更新任务板",
  terminal: "查看终端",
  tracker: "状态追踪",
};

function humanizeLiveToolSummary(raw: string | undefined): string {
  const cleaned = oneLine(raw);
  if (!cleaned) return "Working";
  const failedMatch = /^failed:\s*(.+)$/i.exec(cleaned);
  let body = (failedMatch ? failedMatch[1] : cleaned).trim();
  body = body.replace(/^run\s+/i, "").trim();
  const ccccMatch = /^(?:mcp__?cccc__?)?cccc_([a-z0-9_]+)$/i.exec(body);
  if (ccccMatch) {
    const key = ccccMatch[1].toLowerCase();
    const label = LIVE_CCCC_TOOL_LABELS[key] || key.replace(/_/g, " ");
    return failedMatch ? `失败: ${label}` : label;
  }
  const genericMcp = /^mcp__?([a-z0-9_-]+)__([a-z0-9_-]+)$/i.exec(body);
  if (genericMcp) {
    const label = `${genericMcp[1]}:${genericMcp[2]}`;
    return failedMatch ? `失败: ${label}` : label;
  }
  return cleaned;
}

function isInternalCcccReplyTool(activity: StreamingActivity): boolean {
  const raw = `${activity.tool_name || ""} ${activity.summary || ""}`.toLowerCase();
  return /cccc_message_(?:reply|send)|cccc_inbox_read|cccc_bootstrap/.test(raw);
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

function isActorWorkingStateActive(workingState: string): boolean {
  return workingState === "working" || workingState === "waiting" || workingState === "stuck";
}

function resolveActorWorkingState(actor: Actor): string {
  return String(actor.effective_working_state || "")
    .trim()
    .toLowerCase();
}

function isActorRunning(actor: Actor): boolean {
  if (typeof actor.running === "boolean") return actor.running;
  return Boolean(actor.enabled);
}

function findLastUserMessage(messages: LedgerEvent[]): {
  index: number;
  id: string;
  tsMs: number | null;
  to: string[];
} {
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    const ev = messages[i];
    if (String(ev.kind || "") === "chat.message" && String(ev.by || "") === "user") {
      const data = ev.data as ChatMessageData | undefined;
      const to = Array.isArray(data?.to)
        ? data.to.map((item) => String(item || "").trim()).filter(Boolean)
        : [];
      return {
        index: i,
        id: String(ev.id || "").trim(),
        tsMs: parseTsMs(ev.ts),
        to,
      };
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
    latestState = String(data?.state || "").trim().toLowerCase();
    break;
  }
  return latestState === "failed";
}

function pickOptimisticTargetActor(actors: Actor[], recipients: string[]): Actor | null {
  const runningActors = actors.filter((actor) => !actor.internal_kind && isActorRunning(actor));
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

type FinalizedUserReply = {
  text: string;
  tsMs: number | null;
  eventId: string;
};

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
    if (!by || by === "user" || by === "system") continue;
    const data = ev.data as ChatMessageData | undefined;
    const text = oneLine(data?.text);
    if (!text) continue;
    const recipients = Array.isArray(data?.to)
      ? data.to.map((item) => String(item || "").trim()).filter(Boolean)
      : [];
    const replyTo = String(data?.reply_to || "").trim();
    const onlyPeerTargets =
      recipients.length > 0 &&
      !recipients.includes("user") &&
      !recipients.includes("@all") &&
      recipients.every((target) => target !== "user" && actorById.has(target));
    if (onlyPeerTargets && replyTo !== lastUser.id) continue;

    latest.set(by, {
      text,
      tsMs: parseTsMs(ev.ts),
      eventId: String(ev.id || "").trim(),
    });
  }
  return latest;
}

/**
 * Filters an actor's preview sessions down to ONLY those belonging to the current turn,
 * preventing previous-turn stdout text from leaking under a brand new user message.
 */
function selectCurrentTurnPreviewSessions(
  sessions: HeadlessPreviewSession[] | undefined,
  lastUser: { index: number; id: string; tsMs: number | null },
): HeadlessPreviewSession[] {
  if (!Array.isArray(sessions) || sessions.length === 0) return [];
  if (lastUser.index < 0) return sessions.slice(-1);

  // 1. Exact pendingEventId match for the latest user message.
  if (lastUser.id) {
    const exact = sessions.filter(
      (session) => String(session.pendingEventId || "").trim() === lastUser.id,
    );
    if (exact.length > 0) return exact;
  }

  // 2. Otherwise keep only sessions whose updatedAt is at or after the latest user message
  //    (with a small 1.5s clock jitter allowance) AND still streaming/pending.
  if (lastUser.tsMs !== null) {
    const cutoff = lastUser.tsMs - 1500;
    return sessions.filter((session) => {
      const ts = parseTsMs(session.updatedAt);
      if (ts !== null && ts >= cutoff) return true;
      return false;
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
    if (!by || by === "user" || by === "system") continue;
    const data = ev.data as ChatMessageData | undefined;
    const rawText = String(data?.text || "").trim();
    if (!rawText) continue;
    const recipients = Array.isArray(data?.to)
      ? data.to.map((item) => String(item || "").trim()).filter(Boolean)
      : [];

    const senderActor = actorById.get(by);
    const targetedPeers = recipients.filter(
      (target) =>
        target !== "user" && !target.startsWith("@") && target !== by && actorById.has(target),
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
    if (rowsByActor.has(by) && !recipients.includes("user")) {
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
  messages: LedgerEvent[];
  nowMs?: number;
  /** Latest user message ID explicitly stopped by the user; suppresses optimistic thinking lock. */
  stoppedUserMessageId?: string | null;
}): InlineLiveTurnModel {
  const actors = Array.isArray(args.actors) ? args.actors : [];
  const cards = Array.isArray(args.liveWorkCards) ? args.liveWorkCards : [];
  const messages = Array.isArray(args.messages) ? args.messages : [];
  const nowMs = typeof args.nowMs === "number" && Number.isFinite(args.nowMs) ? args.nowMs : Date.now();
  const stoppedUserMessageId = String(args.stoppedUserMessageId || "").trim();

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
  const userStoppedCurrentTurn =
    Boolean(stoppedUserMessageId) &&
    Boolean(lastUser.id) &&
    stoppedUserMessageId === lastUser.id;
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
    const finalizedReply = finalizedReplies.get(actorId);

    if (managed) {
      const cardActive = card?.phase === "streaming" || card?.phase === "pending";
      const actorActive = running && workingState === "working";
      if (!cardActive && !actorActive) {
        if (finalizedReply) {
          settledActorIds.add(actorId);
        }
        continue;
      }

      // Filter preview sessions strictly to the current user turn so previous-turn text
      // never bleeds into a new turn.
      const scopedSessions = selectCurrentTurnPreviewSessions(card?.previewSessions, lastUser);
      const cardUpdatedMs = parseTsMs(card?.updatedAt);
      const cardMatchesCurrentTurn =
        scopedSessions.length > 0 ||
        lastUser.index < 0 ||
        (lastUser.id !== "" && card?.pendingEventId === lastUser.id) ||
        (cardUpdatedMs !== null &&
          lastUser.tsMs !== null &&
          cardUpdatedMs >= lastUser.tsMs - 1500);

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
      let latestActiveToolTsMs: number | null = null;
      let earliestTsMs: number | null = null;

      // Identify the last activity group containing real (non-internal) tool steps so any
      // pre-tool prose can be folded into completed steps rather than stacked above the final
      // streaming answer (matching the backend's post-tool final segment bridge).
      let lastRealToolGroupIdx = -1;
      for (let gIdx = 0; gIdx < renderGroups.length; gIdx += 1) {
        const g = renderGroups[gIdx];
        if (
          g.kind !== "message" &&
          g.entries.some((e) => e.activity.kind !== "plan" && !isInternalCcccReplyTool(e.activity))
        ) {
          lastRealToolGroupIdx = gIdx;
        }
      }

      for (let gIdx = 0; gIdx < renderGroups.length; gIdx += 1) {
        const group = renderGroups[gIdx];
        const tsMs = parseTsMs(group.ts);
        if (tsMs !== null && (earliestTsMs === null || tsMs < earliestTsMs)) {
          earliestTsMs = tsMs;
        }
        if (group.kind === "message") {
          const text = String(group.entry.text || "").trim();
          if (!text) continue;
          if (isInternalMcpHousekeepingText(text)) continue;
          const phaseNorm = String(group.entry.streamPhase || "").toLowerCase();
          if (phaseNorm === "thinking" || phaseNorm === "reasoning") {
            thoughtParts.push(text);
            continue;
          }
          // Pre-tool commentary belongs to the step trace, keeping the live main block aligned
          // 1:1 with the final bridged bubble for a zero-jump settle.
          if (lastRealToolGroupIdx > gIdx) {
            completedTools.push({
              id: `commentary:${group.id}`,
              kind: "commentary",
              summary: truncateText(text, 92),
              detail: "",
              status: "completed",
            });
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
            if (act.kind === "plan" && Array.isArray(act.plan_entries) && act.plan_entries.length > 0) {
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
            if (isInternalCcccReplyTool(act)) continue;
            const actTsMs = parseTsMs(act.ts || group.ts);
            const step: InlineToolStep = {
              id: entry.id,
              kind: String(act.kind || "tool"),
              summary: truncateText(
                humanizeLiveToolSummary(act.summary || act.tool_name || "Working"),
                92,
              ),
              detail: formatActivityDetail(act),
              status: String(act.status || (entry.live ? "running" : "completed")).toLowerCase(),
            };
            if (entry.live && step.status !== "completed") {
              if (activeTool) completedTools.push(activeTool);
              activeTool = step;
              if (actTsMs !== null) latestActiveToolTsMs = actTsMs;
            } else {
              completedTools.push(step);
            }
          }
        }
      }

      // Critical settle check: once this actor has already posted its finalized chat.message
      // reply for the latest user turn, immediately close out the live turn unless a brand new
      // tool step started AFTER that finalized reply.
      if (finalizedReply) {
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
      const streamPhase = String(card?.streamPhase || "").toLowerCase();
      const phase: InlineLiveActorTurn["phase"] =
        card?.phase === "pending" &&
        narrativeBlocks.length === 0 &&
        !activeTool &&
        !thoughtText &&
        planSteps.length === 0
          ? "queued"
          : (streamPhase === "thinking" ||
                streamPhase === "reasoning" ||
                (Boolean(thoughtText) && narrativeBlocks.length === 0 && !activeTool))
            ? "thinking"
            : "working";

      const startedAtMs =
        earliestTsMs ??
        (lastUser.tsMs !== null
          ? Math.max(lastUser.tsMs, parseTsMs(actor.effective_working_updated_at) ?? lastUser.tsMs)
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
        mode: "structured",
        phase,
        startedAtMs,
        thoughtText,
        planSteps,
        narrativeBlocks,
        completedTools,
        activeTool,
        statusLine,
        statusKey,
        canCancel: running && (cardActive || workingState === "working"),
        needsTerminalFallback: false,
      });
      continue;
    }

    // PTY / unmanaged fallback projection: ensure zero silent black-box waiting.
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
        : workingState === "waiting" || terminalReport?.state === "blocked"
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
      mode: "pty",
      phase: ptyPhase,
      startedAtMs: parseTsMs(actor.effective_working_updated_at) ?? lastUser.tsMs,
      thoughtText: "",
      planSteps: [],
      narrativeBlocks: [],
      completedTools: [],
      activeTool: null,
      statusLine: "",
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
    !userStoppedCurrentTurn &&
    lastUser.index >= 0 &&
    lastUser.tsMs !== null &&
    finalizedReplies.size === 0 &&
    nowMs - lastUser.tsMs >= -5_000 &&
    nowMs - lastUser.tsMs <= 60_000 &&
    !hasFailedDeliveryFor(messages, lastUser.id)
  ) {
    const target = pickOptimisticTargetActor(actors, lastUser.to);
    if (target) {
      const managed = hasManagedRuntimeOutput(target);
      turns.push({
        actorId: target.id,
        actorLabel: String(target.title || target.id),
        runtime: String(target.runtime || "custom").trim() || "custom",
        mode: managed ? "structured" : "pty",
        phase: "thinking",
        startedAtMs: lastUser.tsMs,
        thoughtText: "",
        planSteps: [],
        narrativeBlocks: [],
        completedTools: [],
        activeTool: null,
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

  const delegations =
    turns.length > 0 ? buildDelegations(messages, lastUser.index, actorById) : [];

  const lead = turns[0];
  const headline = lead ? (lead.statusLine ? `${lead.actorLabel} · ${lead.statusLine}` : lead.actorLabel) : "";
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

export function formatElapsedSeconds(startedAtMs: number | null, nowMs: number): string {
  if (startedAtMs === null || !Number.isFinite(startedAtMs)) return "";
  const elapsedSec = Math.max(0, Math.floor((nowMs - startedAtMs) / 1000));
  if (elapsedSec < 60) return `${elapsedSec}s`;
  const mins = Math.floor(elapsedSec / 60);
  const secs = elapsedSec % 60;
  return `${mins}m ${secs}s`;
}
