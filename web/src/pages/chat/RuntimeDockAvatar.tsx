import type { ReactNode } from "react";
import { ActorAvatar } from "../../components/ActorAvatar";
import { classNames } from "../../utils/classNames";
import type { RuntimeDockItem } from "./runtimeDockItems";

/** A member's avatar tile with its status ring drawn beside it. */
export function RuntimeDockAvatar({
  item,
  isDark,
  isSmallScreen,
  isChip,
  lcdRing,
}: {
  item: RuntimeDockItem;
  isDark: boolean;
  isSmallScreen: boolean;
  isChip: boolean;
  lcdRing: ReactNode;
}) {
  return (
    <>
      <ActorAvatar
        avatarUrl={item.actor.avatar_url || undefined}
        avatarBadge={item.actor.avatar_badge || undefined}
        runtime={item.runtime}
        title={item.actorLabel}
        isDark={isDark}
        sizeClassName={isChip ? "h-7 w-7" : isSmallScreen ? "h-[30px] w-[30px]" : "h-8 w-8"}
        textClassName={isChip ? "text-xs" : undefined}
        className={classNames(
          "lcd-tile",
          !isChip && "relative z-10 border-transparent shadow-[0_8px_20px_-14px_rgba(0,0,0,0.45)]",
          !isChip && item.runner === "headless" && "bg-[var(--color-bg-elevated)]",
        )}
      />
      {lcdRing}
    </>
  );
}
