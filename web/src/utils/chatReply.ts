import type { Actor, ChatMessageData, GroupSettings, LedgerEvent, ReplyTarget } from "../types";
import {
  connectGroupLabel,
  isConnectMessage,
  isCrossInstanceInboundMessage,
} from "./crossInstanceMessages";
import { CHET_NAME, CHET_PRINCIPAL, isChetAnswer, isChetMessage } from "./chetIdentity";

type ReplyComposerState = { destGroupId: string; toText: string; replyTarget: ReplyTarget };

export function isEphemeralMessageEventId(eventId: string): boolean {
  const rawId = String(eventId || "").trim();
  if (!rawId) return true;
  return (
    rawId.startsWith("stream:") ||
    rawId.startsWith("pending:") ||
    rawId.startsWith("local:") ||
    rawId.startsWith("local_")
  );
}

export function getReplyEventId(event: LedgerEvent): string {
  if (!event || event.kind !== "chat.message") return "";

  const rawId = String(event.id || "").trim();
  const data =
    event.data && typeof event.data === "object"
      ? (event.data as ChatMessageData & { pending_event_id?: unknown })
      : null;
  const pendingEventId =
    data && typeof data.pending_event_id === "string"
      ? String(data.pending_event_id || "").trim()
      : "";

  if (
    event._retired_bridge ||
    (!isConnectMessage(data) &&
      (isCrossInstanceInboundMessage(event.by, data) ||
        data?.source_platform === "group_bridge_session"))
  )
    return "";
  if (pendingEventId) return pendingEventId;
  if (isEphemeralMessageEventId(rawId)) return "";
  return rawId;
}

export function buildReplyComposerState(
  event: LedgerEvent,
  selectedGroupId: string,
  actors: Actor[],
  groupSettings: GroupSettings | null | undefined,
  /** The selected Group's generation, which a message Chet wrote in it carries. */
  groupGeneration = "",
  sharedWire?: string,
): ReplyComposerState | null {
  const replyEventId = getReplyEventId(event);
  if (!replyEventId) return null;

  const data =
    event.data && typeof event.data === "object" ? (event.data as ChatMessageData) : null;
  const quoteText = data && typeof data.quote_text === "string" ? String(data.quote_text) : "";
  const messageText = data && typeof data.text === "string" ? String(data.text) : "";
  const text = quoteText || messageText;
  const by = String(event.by || "").trim();
  // The daemon resolves a Connect reply from the local canonical event. Remote
  // IDs must never be interpreted in this instance's Group namespace.
  if (data && isConnectMessage(data)) {
    const incoming = !!data.src_instance_id;
    const group = incoming
      ? connectGroupLabel(data.src_group_id || "", data.src_group_title, data.src_instance_name)
      : connectGroupLabel(data.dst_group_id || "", data.dst_group_title, data.dst_instance_name);
    const people = incoming
      ? data.sender_title || data.source_user_id || by
      : data.dst_to?.map((id) => data.dst_actor_titles?.[id] || id).join(", ");
    return {
      destGroupId: selectedGroupId,
      toText: "",
      replyTarget: {
        eventId: replyEventId,
        connectInstanceId: data?.src_instance_id || data?.dst_instance_id,
        by: [group, people].filter(Boolean).join(" · ") || by,
        text: text.slice(0, 100) + (text.length > 100 ? "..." : ""),
      },
    };
  }
  const destination = typeof data?.dst_group_id === "string" ? data.dst_group_id.trim() : "";
  const source = typeof data?.src_group_id === "string" ? data.src_group_id.trim() : "";
  // Migrated deliveries have a transport ID and an unqualified sender. A
  // manual forward also names its source, but is a new local message.
  const qualified = !!source && by.startsWith(`${source}::`);
  const incoming =
    qualified ||
    (!!source &&
      !!data?.src_event_id &&
      data.client_id === `cross_group:${data.src_event_id}:${selectedGroupId}`);
  const groupId = destination || (incoming ? source : "");
  if (groupId) {
    if (groupId === selectedGroupId || (incoming && (!data?.src_event_id || destination)))
      return null;
    // A source record's local audit audience (user) is not the destination.
    // Never invent a Foreman for an unresolved thread.
    const audience = incoming
      ? [qualified ? by.slice(groupId.length + 2) : by]
      : (data?.dst_to ?? data?.to);
    if (!Array.isArray(audience) || !audience.length) return null;
    const to = audience.map((id) => (typeof id === "string" ? id.trim() : ""));
    if (
      to.some((id) => !id || id.includes("::")) ||
      (!incoming && !data?.dst_to && to.some((id) => id === "user" || id === "@user"))
    )
      return null;
    const body =
      messageText.trim() || data?.attachments?.find((file) => file.title?.trim())?.title || "";
    return {
      // The editable audience stays local. Only the quoted thread determines this reply.
      destGroupId: selectedGroupId,
      toText: "",
      replyTarget: {
        eventId: replyEventId,
        by,
        text: body.slice(0, 100) + (body.length > 100 ? "..." : ""),
        crossGroup: { groupId, to, direction: incoming ? "incoming" : "outgoing" },
      },
    };
  }
  const seal = data?.sg;
  if (
    seal &&
    sharedWire !== undefined &&
    (seal.wire_group ?? event.group_id ?? selectedGroupId) !== sharedWire
  )
    return null;
  const sharedChat = Boolean(sharedWire || seal || data?.group_chat);
  const addressAuthor =
    by.startsWith("user:") ||
    (by && by !== "user" && actors.some((actor) => String(actor.id || "") === by));
  // A sender that is not a current member (an external tool, or an Actor that
  // left) cannot receive the reply. Address the message's own audience instead:
  // a notice sent to @foreman is answered to @foreman.
  const authorIsUnavailableActor =
    by && by !== "user" && by !== "system" && !by.startsWith("svc:") && !addressAuthor;
  const originalTo = Array.isArray(data?.to)
    ? data.to.map((token: string) => String(token || "").trim()).filter(Boolean)
    : [];
  const originalAgents = originalTo.filter((token) => token !== "user");
  const policy = groupSettings?.default_send_to || "foreman";
  // Replies to an ordinary Chet message use the daemon's service route. The
  // user can correct a delegated answer in the same thread with its requester.
  const currentChet = isChetMessage(event, groupGeneration);
  const correctsAnswer = currentChet && isChetAnswer(event);
  // Keep the author on the quote. Never copy a person's address or an old
  // human audience into the shared composer.
  const ownChat =
    by === "user" &&
    (data?.group_chat ||
      originalTo.every((id) => id === "user" || id === "@user" || id.startsWith("user:")));
  const quoteOnly = sharedChat && (by.startsWith("user:") || ownChat);
  const defaultTo = quoteOnly
    ? []
    : correctsAnswer
      ? originalTo
      : by === CHET_PRINCIPAL
        ? []
        : addressAuthor || (sharedChat && authorIsUnavailableActor)
          ? [by]
          : authorIsUnavailableActor
            ? originalAgents.length > 0
              ? originalAgents
              : policy === "foreman"
                ? ["@foreman"]
                : []
            : originalTo.length > 0
              ? originalTo
              : policy === "foreman"
                ? ["@foreman"]
                : [];
  // Named Chet only where the message row names it; otherwise the bare principal shows.
  const body = sharedChat && !currentChet ? messageText : text;
  const replyBy = currentChet
    ? CHET_NAME
    : !sharedChat && by === "user" && defaultTo.length > 0
      ? defaultTo.join(", ")
      : String(event.by || "unknown");

  return {
    destGroupId: String(selectedGroupId || "").trim(),
    toText: defaultTo.join(", "),
    replyTarget: {
      eventId: replyEventId,
      by: replyBy,
      text: body.slice(0, 100) + (body.length > 100 ? "..." : ""),
      ...(by === CHET_PRINCIPAL && !correctsAnswer ? { toChet: true } : {}),
    },
  };
}
