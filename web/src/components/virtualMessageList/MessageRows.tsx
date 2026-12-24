import type { MutableRefObject } from "react";
import type { ChatDisplayEvent } from "../../hooks/chat/chatInternalChatter";
import type { Actor, AgentState, LedgerEvent } from "../../types";
import { MessageBubble, type MessageBubbleProps } from "../MessageBubble";
import { getReplyQuoteText, getStableMessageKey } from "../virtualMessageListHelpers";
import { InternalChatterCollapseBar, InternalChatterCollapsedRow } from "./InternalChatterRow";
import { VirtualMessageRow } from "./VirtualMessageRow";
import { getMessageRowGrouping } from "./grouping";
import { DayDivider } from "./DayDivider";
import { dayStartingAt } from "./days";
import type { VirtualMessageListProps } from "./types";

type MessageRowsProps = Pick<
  VirtualMessageListProps,
  | "actors"
  | "taskById"
  | "isDark"
  | "readOnly"
  | "groupId"
  | "groupLabelById"
  | "webModelDeliveryStatusByEventId"
  | "onReply"
  | "onShowRecipients"
  | "onViewContext"
  | "onCopyLink"
  | "onTogglePin"
  | "onRelay"
  | "onOpenSource"
  | "onOpenPresentationRef"
  | "onOpenTaskRef"
> & {
  messages: ChatDisplayEvent[];
  shouldVirtualize: boolean;
  virtualItems: { key: React.Key; index: number; start: number }[];
  totalVirtualSize: number;
  nonVirtualTopMargin: number;
  nonVirtualBottomInset: number;
  contentRef: MutableRefObject<HTMLDivElement | null>;
  messageTextById: ReadonlyMap<string, string>;
  actorById: Map<string, Actor>;
  agentStateById: Map<string, AgentState>;
  displayNameMap: Map<string, string>;
  sharedNames?: MessageBubbleProps["sharedNames"];
  effectiveHighlightEventId?: string;
  onOpenReplyTarget: (eventId: string) => void;
  onExpandChatterGroup?: (groupId: string) => void;
  onCollapseChatterGroup?: (groupId: string) => void;
  measureElement: (node: Element | null) => void;
};

export function MessageRows({
  messages,
  shouldVirtualize,
  virtualItems,
  totalVirtualSize,
  nonVirtualTopMargin,
  nonVirtualBottomInset,
  contentRef,
  messageTextById,
  actorById,
  actors,
  agentStateById,
  displayNameMap,
  sharedNames,
  taskById,
  isDark,
  readOnly,
  groupId,
  groupLabelById,
  webModelDeliveryStatusByEventId,
  effectiveHighlightEventId,
  onReply,
  onShowRecipients,
  onCopyLink,
  onTogglePin,
  onViewContext,
  onRelay,
  onOpenSource,
  onOpenPresentationRef,
  onOpenTaskRef,
  onOpenReplyTarget,
  onExpandChatterGroup,
  onCollapseChatterGroup,
  measureElement,
}: MessageRowsProps) {
  const common = {
    actorById,
    actors,
    displayNameMap,
    sharedNames,
    taskById,
    isDark,
    readOnly,
    groupId,
    groupLabelById,
    onCopyLink,
    onTogglePin,
    onViewContext,
    onRelay,
    onOpenSource,
    onOpenPresentationRef,
    onOpenTaskRef,
    onOpenReplyTarget,
  };
  const deliveryStatus = (message: LedgerEvent) =>
    message.id ? webModelDeliveryStatusByEventId?.[String(message.id)] : undefined;

  if (shouldVirtualize) {
    return (
      <div
        ref={contentRef}
        className="chat-reading-width"
        data-message-column
        style={{
          height: `${totalVirtualSize}px`,
          width: "100%",
          position: "relative",
          contain: "layout paint",
          // Paint containment clips at the column edge; let rows paint into the gutter as a
          // short list does, for the ink bar of a message a jump lands on (lcd.css).
          overflowClipMargin: "0.5rem",
        }}
      >
        {virtualItems.map((virtualRow) => {
          const message = messages[virtualRow.index];
          const previous = virtualRow.index > 0 ? messages[virtualRow.index - 1] : undefined;
          const day = dayStartingAt(previous, message);
          const grouping = day
            ? { collapseHeader: false, compactSpacing: false, sameSender: false }
            : getMessageRowGrouping(previous, message);
          return (
            <VirtualMessageRow
              {...common}
              key={virtualRow.key}
              virtualRow={virtualRow}
              message={message}
              resolvedReplyQuoteText={getReplyQuoteText(message, messageTextById)}
              collapseHeader={grouping.collapseHeader}
              compactSpacing={grouping.compactSpacing}
              sameSender={grouping.sameSender}
              dayDivider={day ? day.getTime() : null}
              agentState={agentStateById.get(String(message.by || "")) || null}
              webModelDeliveryStatus={deliveryStatus(message)}
              highlightEventId={effectiveHighlightEventId}
              onReply={onReply}
              onShowRecipients={onShowRecipients}
              onExpandChatterGroup={onExpandChatterGroup}
              onCollapseChatterGroup={onCollapseChatterGroup}
              measureElement={measureElement}
            />
          );
        })}
      </div>
    );
  }

  return (
    <div
      ref={contentRef}
      className="chat-reading-width"
      data-message-column
      style={{ marginTop: nonVirtualTopMargin }}
    >
      {messages.map((message, index) => {
        if (message._chatterGroup && onExpandChatterGroup) {
          return (
            <div
              key={String(getStableMessageKey(message, index))}
              data-index={index}
              data-message-row="true"
              data-message-id={message.id ? String(message.id) : ""}
              className="pb-2"
            >
              <InternalChatterCollapsedRow
                group={message._chatterGroup}
                displayNameMap={displayNameMap}
                onExpand={onExpandChatterGroup}
              />
            </div>
          );
        }
        const previous = index > 0 ? messages[index - 1] : undefined;
        const day = dayStartingAt(previous, message);
        const grouping = day
          ? { collapseHeader: false, compactSpacing: false, sameSender: false }
          : getMessageRowGrouping(previous, message);
        return (
          <div
            key={String(getStableMessageKey(message, index))}
            data-index={index}
            data-message-row="true"
            data-message-id={message.id ? String(message.id) : ""}
            data-voice-viewable={
              message.kind === "chat.message" &&
              message.by !== "user" &&
              !message._streaming &&
              !readOnly
                ? "true"
                : undefined
            }
            className={grouping.compactSpacing ? "pb-2" : "pb-4"}
          >
            {day ? <DayDivider day={day} /> : null}
            {message._chatterExpandedHeader && onCollapseChatterGroup ? (
              <InternalChatterCollapseBar
                header={message._chatterExpandedHeader}
                onCollapse={onCollapseChatterGroup}
              />
            ) : null}
            <MessageBubble
              {...common}
              event={message}
              resolvedReplyQuoteText={getReplyQuoteText(message, messageTextById)}
              agentState={agentStateById.get(String(message.by || "")) || null}
              webModelDeliveryStatus={deliveryStatus(message)}
              isHighlighted={
                !!effectiveHighlightEventId &&
                String(message.id || "") === String(effectiveHighlightEventId)
              }
              collapseHeader={grouping.collapseHeader}
              sameSender={grouping.sameSender}
              onReply={() => onReply(message)}
              onShowRecipients={() => {
                if (message.id) onShowRecipients(String(message.id));
              }}
            />
          </div>
        );
      })}
      {nonVirtualBottomInset > 0 && (
        <div aria-hidden="true" style={{ height: nonVirtualBottomInset }} />
      )}
    </div>
  );
}
