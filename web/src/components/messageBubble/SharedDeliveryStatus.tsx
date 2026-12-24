import { useTranslation } from "react-i18next";
import { classNames } from "../../utils/classNames";
import { Popover, PopoverContent, PopoverTrigger } from "../ui/popover";

/** 共享群聊中本人发出消息的成员设备送达摘要（仅反映设备接收，不推断真人阅读）。 */
export interface SharedDeliverySummary {
  received: readonly string[];
  pending: readonly string[];
}

export function SharedDeliveryStatus({
  delivery,
  readOnly,
  align = "end",
}: {
  delivery?: SharedDeliverySummary | null;
  readOnly?: boolean;
  align?: "start" | "end";
}) {
  const { t } = useTranslation("chat");
  if (!delivery) return null;

  const receivedCount = delivery.received.length;
  const pendingCount = delivery.pending.length;
  const total = receivedCount + pendingCount;
  if (total === 0) return null;

  const allReceived = pendingCount === 0;
  const tone = allReceived ? "ok" : "muted";
  const summaryLabel =
    allReceived && total === 1
      ? t("sharedDelivery.deliveredOne")
      : receivedCount === 0
        ? t("sharedDelivery.unconfirmed")
        : t("sharedDelivery.deliveredCount", { delivered: receivedCount, total });
  const detailAriaLabel = t("sharedDelivery.showDetails", { delivered: receivedCount, total });

  if (readOnly) {
    return (
      <span
        className={classNames(
          "inline-flex min-w-0 max-w-full items-center gap-1 px-1 py-0.5 text-xs font-medium tracking-tight",
          allReceived ? "text-[var(--color-text-secondary)]" : "text-[var(--color-text-tertiary)]",
        )}
        data-status-tone={tone}
        data-shared-delivery={allReceived ? "all" : "partial"}
      >
        <span className="truncate">{summaryLabel}</span>
      </span>
    );
  }

  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type="button"
          className={classNames(
            "touch-target-sm inline-flex min-w-0 max-w-full cursor-pointer items-center gap-1 rounded-md border-0 bg-transparent px-1.5 py-0.5 text-xs font-medium tracking-tight transition-colors",
            "hover:bg-[var(--glass-tab-bg-hover)] data-[state=open]:bg-[var(--glass-tab-bg-hover)]",
            "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-accent)] focus-visible:ring-offset-1",
            allReceived
              ? "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
              : "text-[var(--color-text-tertiary)] hover:text-[var(--color-text-secondary)]",
          )}
          data-status-tone={tone}
          data-shared-delivery={allReceived ? "all" : "partial"}
          aria-label={detailAriaLabel}
        >
          <span className="truncate">{summaryLabel}</span>
        </button>
      </PopoverTrigger>
      <PopoverContent
        side="top"
        align={align}
        sideOffset={6}
        collisionPadding={12}
        data-shared-delivery-popover
        className="w-56 max-w-[min(18rem,calc(100vw-2rem))] p-2.5 text-xs"
      >
        <div className="space-y-2.5">
          {delivery.received.length > 0 ? (
            <div data-shared-delivery-group="received" className="space-y-1">
              <div className="text-[11px] font-medium text-[var(--color-text-tertiary)]">
                {t("sharedDelivery.receivedHeading", { count: delivery.received.length })}
              </div>
              <ul className="space-y-1">
                {delivery.received.map((name, index) => (
                  <li
                    key={`received-${index}-${name}`}
                    className="flex items-center justify-between gap-2 text-[var(--color-text-primary)]"
                  >
                    <span className="min-w-0 truncate" title={name}>
                      {name}
                    </span>
                    <span
                      aria-hidden="true"
                      className="shrink-0 text-[11px] font-semibold text-[var(--color-text-secondary)]"
                    >
                      ✓
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
          {delivery.received.length > 0 && delivery.pending.length > 0 ? (
            <div className="border-t border-[var(--glass-border-subtle)]" />
          ) : null}
          {delivery.pending.length > 0 ? (
            <div data-shared-delivery-group="pending" className="space-y-1">
              <div className="text-[11px] font-medium text-[var(--color-text-tertiary)]">
                {t("sharedDelivery.pendingHeading", { count: delivery.pending.length })}
              </div>
              <ul className="space-y-1">
                {delivery.pending.map((name, index) => (
                  <li
                    key={`pending-${index}-${name}`}
                    className="flex items-center justify-between gap-2 text-[var(--color-text-secondary)]"
                  >
                    <span className="min-w-0 truncate" title={name}>
                      {name}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
        </div>
      </PopoverContent>
    </Popover>
  );
}
