import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { useActorDisplayNameMap } from "../../hooks/useActorDisplayName";
import type { ChatFilter } from "../../stores/useUIStore";
import type { Actor } from "../../types";

/**
 * 仅在进入非默认筛选视图（已固定、附件、与我相关、特定发言者）时显示的一行轻量提示条，
 * 提供当前视图说明与一键返回全部（同时支持 Esc 退出）。
 */
export function ActiveFilterBanner({
  filter,
  senders,
  actors,
  pinnedCount,
  onClear,
}: {
  filter: ChatFilter;
  senders: readonly string[];
  actors: Actor[];
  pinnedCount: number | null;
  onClear: () => void;
}) {
  const { t } = useTranslation("chat");
  const displayNameMap = useActorDisplayNameMap(actors);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      const target = event.target instanceof Element ? event.target : null;
      if (
        target?.closest(
          'input, textarea, select, [contenteditable="true"], [role="dialog"], [role="menu"]',
        )
      ) {
        return;
      }
      onClear();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onClear]);

  const filterLabel =
    filter === "pinned"
      ? t("filterPinned")
      : filter === "attachments"
        ? t("filterAttachments")
        : filter === "user"
          ? t("filterUser")
          : "";

  const senderLabels = senders.map((id) =>
    id === "user" ? t("you") : displayNameMap.get(id) || id,
  );

  return (
    <div
      className="flex min-h-[44px] min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 text-sm md:min-h-9"
      role="status"
      data-active-filter-banner={filter}
    >
      {filterLabel ? (
        <span className="flex-none font-semibold text-[var(--color-text-primary)]">
          {filterLabel}
        </span>
      ) : null}
      {filter === "pinned" && pinnedCount !== null ? (
        <span
          className="flex-none text-xs tabular-nums text-[var(--color-text-tertiary)]"
          data-pinned-count
        >
          {pinnedCount}
        </span>
      ) : null}
      {senderLabels.length > 0 ? (
        <span className="min-w-0 truncate text-xs text-[var(--color-text-secondary)]">
          {t("senderFilter")}: {senderLabels.join("、")}
        </span>
      ) : null}
      <span className="ml-auto flex flex-none items-center gap-1">
        <Button
          type="button"
          variant="outline"
          size="sm"
          data-lcd-key
          data-active-filter-exit
          onClick={onClear}
        >
          {t("filterAll")}
        </Button>
      </span>
    </div>
  );
}
