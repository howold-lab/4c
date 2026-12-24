import { memo, useCallback } from "react";
import type { ChatDisplayEvent } from "../../hooks/chat/chatInternalChatter";
import type {
  Actor,
  AgentState,
  LedgerEvent,
  PresentationMessageRef,
  Task,
  TaskMessageRef,
} from "../../types";
import type { WebModelDeliveryStatus } from "../../utils/webModelDeliveryStatus";
import { MessageBubble, type MessageBubbleProps } from "../MessageBubble";
import { DayDivider } from "./DayDivider";
import { InternalChatterCollapseBar, InternalChatterCollapsedRow } from "./InternalChatterRow";

type VirtualMessageRowProps = {
  virtualRow: { key: React.Key; index: number; start: number };
  message: ChatDisplayEvent;
  resolvedReplyQuoteText?: string;
  collapseHeader?: boolean;
  compactSpacing?: boolean;
  sameSender?: boolean;
  /** The day this message starts, when a date divider goes above it. */
  dayDivider?: number | null;
  actorById: Map<string, Actor>;
  actors: Actor[];
  displayNameMap: Map<string, string>;
  sharedNames?: MessageBubbleProps["sharedNames"];
  agentState: AgentState | null;
  taskById: Map<string, Task>;
  isDark: boolean;
  readOnly?: boolean;
  groupId: string;
  groupLabelById: Record<string, string>;
  webModelDeliveryStatus?: WebModelDeliveryStatus;
  highlightEventId?: string;
  onReply: (event: LedgerEvent) => void;
  onShowRecipients: (eventId: string) => void;
  onCopyLink?: (eventId: string) => void;
  onTogglePin?: (eventId: string, pinned: boolean) => void;
  onRelay?: (event: LedgerEvent) => void;
  onOpenSource?: (srcGroupId: string, srcEventId: string) => void;
  onOpenPresentationRef?: (
    ref: PresentationMessageRef,
    event: LedgerEvent,
    refIndex: number,
  ) => void;
  onOpenTaskRef?: (ref: TaskMessageRef, event: LedgerEvent) => void;
  onOpenReplyTarget?: (replyToEventId: string) => void;
  onExpandChatterGroup?: (groupId: string) => void;
  onCollapseChatterGroup?: (groupId: string) => void;
  measureElement: (node: Element | null) => void;
};

export const VirtualMessageRow = memo(function VirtualMessageRow({
  virtualRow,
  message,
  resolvedReplyQuoteText,
  collapseHeader,
  compactSpacing,
  sameSender,
  dayDivider,
  measureElement,
  highlightEventId,
  onReply,
  onShowRecipients,
  onExpandChatterGroup,
  onCollapseChatterGroup,
  ...messageBubbleProps
}: VirtualMessageRowProps) {
  const attachMeasuredRow = useCallback(
    (node: HTMLDivElement | null) => measureElement(node),
    [measureElement],
  );
  if (message._chatterGroup && onExpandChatterGroup) {
    return (
      <div
        data-index={virtualRow.index}
        data-message-row="true"
        data-message-id={message.id ? String(message.id) : ""}
        ref={attachMeasuredRow}
        style={{
          position: "absolute",
          top: 0,
          left: 0,
          width: "100%",
          transform: `translateY(${virtualRow.start}px)`,
        }}
        className="pb-2"
      >
        <InternalChatterCollapsedRow
          group={message._chatterGroup}
          displayNameMap={messageBubbleProps.displayNameMap}
          onExpand={onExpandChatterGroup}
        />
      </div>
    );
  }
  return (
    <div
      data-index={virtualRow.index}
      data-message-row="true"
      data-message-id={message.id ? String(message.id) : ""}
      data-voice-viewable={
        message.kind === "chat.message" &&
        message.by !== "user" &&
        !message._streaming &&
        !messageBubbleProps.readOnly
          ? "true"
          : undefined
      }
      ref={attachMeasuredRow}
      style={{
        position: "absolute",
        top: 0,
        left: 0,
        width: "100%",
        transform: `translateY(${virtualRow.start}px)`,
      }}
      className={compactSpacing ? "pb-2" : "pb-4"}
    >
      {dayDivider ? <DayDivider day={new Date(dayDivider)} /> : null}
      {message._chatterExpandedHeader && onCollapseChatterGroup ? (
        <InternalChatterCollapseBar
          header={message._chatterExpandedHeader}
          onCollapse={onCollapseChatterGroup}
        />
      ) : null}
      <MessageBubble
        {...messageBubbleProps}
        event={message}
        resolvedReplyQuoteText={resolvedReplyQuoteText}
        collapseHeader={collapseHeader}
        sameSender={sameSender}
        isHighlighted={!!highlightEventId && String(message.id || "") === String(highlightEventId)}
        onReply={() => onReply(message)}
        onShowRecipients={() => {
          if (message.id) onShowRecipients(String(message.id));
        }}
      />
    </div>
  );
});
