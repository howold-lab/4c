import type { ChatMessageData, LedgerEvent } from "../../types";
import { isConnectMessage, isCrossInstanceInboundMessage } from "../../utils/crossInstanceMessages";
import { isInboundCopy } from "../../utils/inboundCopy";

export interface InternalChatterGroupMeta {
  /** 基于组内首条消息 ID 生成的稳定标识，用于单组展开/收起状态追踪。 */
  groupId: string;
  /** 该连续协作段包含的全部原始消息（保持原时间顺序）。 */
  events: LedgerEvent[];
  /** 去重后的参与发言者 ID（按出现顺序）。 */
  senders: string[];
  /** 去重后的收件人 ID（按出现顺序）。 */
  recipients: string[];
}

export interface InternalChatterExpandedHeader {
  groupId: string;
  count: number;
  senders: string[];
}

export type ChatDisplayEvent = LedgerEvent & {
  /** 折叠态占位行元数据；存在时列表渲染为紧凑折叠横条而非普通气泡。 */
  _chatterGroup?: InternalChatterGroupMeta;
  /** 展开态首条消息附带的轻收起栏元数据，便于看完后一键折回。 */
  _chatterExpandedHeader?: InternalChatterExpandedHeader;
};

const USER_VISIBLE_TARGETS = new Set(["user", "@user", "@all", "all"]);

function normalizeTarget(raw: unknown): string {
  return String(raw || "")
    .trim()
    .toLowerCase();
}

function isCrossGroupOrRemoteMessage(event: LedgerEvent, data: ChatMessageData): boolean {
  const sender = String(event.by || "").trim();
  if (sender.includes("::")) return true;
  if (isInboundCopy(event)) return true;
  if (isCrossInstanceInboundMessage(sender, data)) return true;
  if (isConnectMessage(data)) return true;
  if (String(data.dst_group_id || "").trim()) return true;
  if (String(data.source_platform || "").trim()) return true;
  if (data.connect_message || data.sg) return true;
  return false;
}

/**
 * 判断消息是否属于纯 Agent 内部协作（不含用户收发、不含广播、不含待用户拍板的决策卡片，
 * 也不含跨组、跨设备 Connect、共享工作组及外部平台桥接消息）。
 * 宁漏勿误：任何可能面向用户或来自/发往远端的消息都保持原样展开。
 */
export function isInternalAgentChatter(event: LedgerEvent): boolean {
  if (!event || event.kind !== "chat.message") return false;
  if (event._streaming) return false;
  const sender = String(event.by || "").trim();
  if (!sender || sender === "user" || sender === "system") return false;
  const data = event.data as (ChatMessageData & { _optimistic?: unknown }) | undefined;
  if (!data || data._optimistic) return false;
  if (data.question) return false;
  if (isCrossGroupOrRemoteMessage(event, data)) return false;
  const to = Array.isArray(data.to) ? data.to : [];
  if (to.length === 0) return false;
  return to.every((target) => {
    const normalized = normalizeTarget(target);
    return normalized.length > 0 && !USER_VISIBLE_TARGETS.has(normalized);
  });
}

function buildGroupId(firstEvent: LedgerEvent, fallbackIndex: number): string {
  const rawId = String(firstEvent.id || "").trim();
  return rawId ? `chatter:${rawId}` : `chatter:idx:${fallbackIndex}`;
}

function collectParticipants(events: readonly LedgerEvent[]): {
  senders: string[];
  recipients: string[];
} {
  const senders: string[] = [];
  const seenSenders = new Set<string>();
  const recipients: string[] = [];
  const seenRecipients = new Set<string>();
  for (const event of events) {
    const by = String(event.by || "").trim();
    if (by && !seenSenders.has(by)) {
      seenSenders.add(by);
      senders.push(by);
    }
    const to = Array.isArray((event.data as ChatMessageData | undefined)?.to)
      ? ((event.data as ChatMessageData).to as string[])
      : [];
    for (const target of to) {
      const id = String(target || "").trim();
      if (id && !seenRecipients.has(id)) {
        seenRecipients.add(id);
        recipients.push(id);
      }
    }
  }
  return { senders, recipients };
}

/**
 * 将主时间线中连续的 Agent 内部协作消息折叠为轻量占位项。
 * - `enabled === false` 时直接原样返回；
 * - 命中 `expandedGroupIds` 或 `keepVisibleIds`（跳转/高亮目标）的协作段保持展开并附带轻收起头。
 */
export function collapseInternalAgentChatter(
  messages: readonly LedgerEvent[],
  options: {
    enabled: boolean;
    expandedGroupIds?: ReadonlySet<string>;
    keepVisibleIds?: ReadonlySet<string>;
  },
): ChatDisplayEvent[] {
  if (!options.enabled || messages.length === 0) {
    return messages as ChatDisplayEvent[];
  }
  const expanded = options.expandedGroupIds;
  const keepVisible = options.keepVisibleIds;
  const result: ChatDisplayEvent[] = [];

  let i = 0;
  while (i < messages.length) {
    if (!isInternalAgentChatter(messages[i])) {
      result.push(messages[i]);
      i += 1;
      continue;
    }
    const start = i;
    while (i < messages.length && isInternalAgentChatter(messages[i])) {
      i += 1;
    }
    const segment = messages.slice(start, i);
    const groupId = buildGroupId(segment[0], start);
    const { senders, recipients } = collectParticipants(segment);
    const forceReveal =
      Boolean(expanded?.has(groupId)) ||
      (keepVisible != null &&
        keepVisible.size > 0 &&
        segment.some((event) => {
          const id = String(event.id || "").trim();
          return id.length > 0 && keepVisible.has(id);
        }));

    if (forceReveal) {
      result.push({
        ...segment[0],
        _chatterExpandedHeader: { groupId, count: segment.length, senders },
      });
      for (let j = 1; j < segment.length; j += 1) {
        result.push(segment[j]);
      }
    } else {
      const first = segment[0];
      const last = segment[segment.length - 1];
      result.push({
        id: groupId,
        ts: last.ts ?? first.ts,
        kind: "chat.message",
        group_id: first.group_id,
        by: first.by,
        data: { text: "", to: recipients },
        _chatterGroup: { groupId, events: segment, senders, recipients },
      });
    }
  }
  return result;
}

/** 统计当前消息列表中存在多少个可折叠的 Agent 内部协作段和总条数。 */
export function countInternalAgentChatter(messages: readonly LedgerEvent[]): {
  groups: number;
  messages: number;
} {
  let groups = 0;
  let count = 0;
  let i = 0;
  while (i < messages.length) {
    if (!isInternalAgentChatter(messages[i])) {
      i += 1;
      continue;
    }
    groups += 1;
    while (i < messages.length && isInternalAgentChatter(messages[i])) {
      count += 1;
      i += 1;
    }
  }
  return { groups, messages: count };
}

/** 根据目标消息 ID 查找其所属的内部协作折叠组 ID（用于引用跳转自动展开）。 */
export function findChatterGroupIdForEvent(
  messages: readonly LedgerEvent[],
  targetEventId: string,
): string | null {
  const target = String(targetEventId || "").trim();
  if (!target) return null;
  let i = 0;
  while (i < messages.length) {
    if (!isInternalAgentChatter(messages[i])) {
      i += 1;
      continue;
    }
    const start = i;
    const groupId = buildGroupId(messages[start], start);
    while (i < messages.length && isInternalAgentChatter(messages[i])) {
      if (String(messages[i].id || "").trim() === target) {
        return groupId;
      }
      i += 1;
    }
  }
  return null;
}

function resolveActorLabel(id: string, displayNameMap: ReadonlyMap<string, string>): string {
  const clean = String(id || "").trim();
  if (!clean) return "";
  return displayNameMap.get(clean) || clean;
}

function uniqueLabels(
  ids: readonly string[],
  displayNameMap: ReadonlyMap<string, string>,
): string[] {
  const result: string[] = [];
  const seen = new Set<string>();
  for (const id of ids) {
    const label = resolveActorLabel(id, displayNameMap);
    if (label && !seen.has(label)) {
      seen.add(label);
      result.push(label);
    }
  }
  return result;
}

function formatNameList(names: readonly string[], maxVisible: number, separator: string): string {
  if (names.length <= maxVisible) return names.join(separator);
  return `${names.slice(0, maxVisible).join(separator)} +${names.length - maxVisible}`;
}

/**
 * 格式化折叠横条上的「谁发给谁」摘要：
 * - 单发信人发给一个或多个收件人：`A → B` / `A → B、C`
 * - 多人发给同一收件人：`A、B → C`
 * - 两人互发：`A ↔ B`
 * - 多人多向协作：汇总全部参与的发/收件人（含仅收未回者）。
 */
export function formatInternalChatterParticipants(
  group: Pick<InternalChatterGroupMeta, "senders" | "recipients">,
  displayNameMap: ReadonlyMap<string, string>,
  separator = "、",
): string {
  const senderLabels = uniqueLabels(group.senders, displayNameMap);
  const recipientLabels = uniqueLabels(group.recipients, displayNameMap);

  if (senderLabels.length === 1 && recipientLabels.length >= 1) {
    return `${senderLabels[0]} → ${formatNameList(recipientLabels, 2, separator)}`;
  }

  if (
    recipientLabels.length === 1 &&
    senderLabels.length >= 2 &&
    !senderLabels.includes(recipientLabels[0])
  ) {
    return `${formatNameList(senderLabels, 2, separator)} → ${recipientLabels[0]}`;
  }

  const allLabels: string[] = [];
  const seen = new Set<string>();
  for (const label of [...senderLabels, ...recipientLabels]) {
    if (!seen.has(label)) {
      seen.add(label);
      allLabels.push(label);
    }
  }

  if (allLabels.length === 2) {
    const bidirectional = senderLabels.length >= 2;
    return `${allLabels[0]} ${bidirectional ? "↔" : "→"} ${allLabels[1]}`;
  }

  return formatNameList(allLabels, 3, separator);
}

/** 构造悬停提示，按顺序列出每条折叠消息的「发件人 → 收件人」明细。 */
export function formatInternalChatterTooltip(
  group: Pick<InternalChatterGroupMeta, "events">,
  displayNameMap: ReadonlyMap<string, string>,
  separator = "、",
): string | undefined {
  const lines: string[] = [];
  const maxLines = 6;
  for (const event of group.events.slice(0, maxLines)) {
    const by = resolveActorLabel(String(event.by || ""), displayNameMap);
    const rawTo = Array.isArray((event.data as ChatMessageData | undefined)?.to)
      ? ((event.data as ChatMessageData).to as string[])
      : [];
    const targets = uniqueLabels(rawTo, displayNameMap);
    if (by && targets.length > 0) {
      lines.push(`${by} → ${targets.join(separator)}`);
    } else if (by) {
      lines.push(by);
    }
  }
  if (group.events.length > maxLines) {
    lines.push(`+${group.events.length - maxLines}`);
  }
  return lines.length > 0 ? lines.join("\n") : undefined;
}
