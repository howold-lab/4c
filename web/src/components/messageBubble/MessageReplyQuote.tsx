import { useTranslation } from "react-i18next";
import { classNames } from "../../utils/classNames";

/**
 * The excerpt a reply quotes. It is a short snapshot: when it leads to the
 * replied message, the whole quote is that link and two lines of it show;
 * otherwise all of it shows, since nothing else would.
 */
export function MessageReplyQuote({
  text,
  replyToEventId,
  onOpenReplyTarget,
}: {
  text: string;
  replyToEventId?: string;
  onOpenReplyTarget?: (id: string) => void;
}) {
  const { t } = useTranslation("chat");
  const quoteClass =
    "mb-2 flex w-fit max-w-full min-w-0 items-start rounded-r-md border-l-2 border-[var(--glass-border)] bg-[var(--glass-tab-bg)]/55 py-1 pl-2.5 pr-2.5 text-left text-xs text-[var(--color-text-tertiary)]";
  const content = (clamped: boolean) => (
    <span
      data-message-quote-text
      className={classNames(
        "min-w-0 whitespace-pre-wrap break-words leading-4 [overflow-wrap:anywhere]",
        clamped && "line-clamp-2",
      )}
    >
      {text}
    </span>
  );
  if (!replyToEventId || !onOpenReplyTarget) {
    return (
      <div className={quoteClass} data-message-quote>
        {content(false)}
      </div>
    );
  }
  return (
    <button
      type="button"
      className={classNames(
        quoteClass,
        "transition-colors hover:border-[var(--color-text-tertiary)] hover:bg-[var(--glass-tab-bg)] hover:text-[var(--color-text-secondary)] focus-visible:outline-2 focus-visible:outline-offset-2",
      )}
      title={t("jumpToRepliedMessage")}
      data-message-quote
      onClick={(event) => {
        event.stopPropagation();
        onOpenReplyTarget(replyToEventId);
      }}
    >
      <span className="sr-only">{t("jumpToRepliedMessage")}: </span>
      {content(true)}
    </button>
  );
}
