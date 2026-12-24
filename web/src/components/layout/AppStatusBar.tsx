import { useTranslation } from "react-i18next";
import { HostStatusLine } from "../../features/hostStatus/HostStatusLine";

/**
 * 桌面端 24px 极细状态底栏：承接主机资源读数与连接状态，
 * 释放侧栏底部高度，保持桌面工作台质感。
 */
export function AppStatusBar({
  hostStatusEnabled,
  sseStatus,
  groupTitle,
  runningActorCount,
  totalActorCount,
}: {
  hostStatusEnabled: boolean;
  sseStatus: "connected" | "connecting" | "disconnected";
  groupTitle?: string;
  runningActorCount: number;
  totalActorCount: number;
}) {
  const { t } = useTranslation("layout");
  const connectionTone =
    sseStatus === "connected"
      ? "bg-emerald-500/80"
      : sseStatus === "connecting"
        ? "bg-amber-400"
        : "bg-rose-400";

  return (
    <div
      data-app-status-bar
      className="hidden h-6 shrink-0 select-none items-center justify-between gap-4 border-t border-[var(--glass-border-subtle)] bg-[var(--color-sidebar-bg)] px-2.5 text-[11px] leading-none text-[var(--color-text-tertiary)] tabular-nums md:flex"
    >
      <div className="flex min-w-0 items-center gap-2">
        <HostStatusLine enabled={hostStatusEnabled} variant="statusbar" />
      </div>
      <div className="flex shrink-0 items-center gap-3">
        {groupTitle ? (
          <span className="max-w-44 truncate text-[var(--color-text-tertiary)]">{groupTitle}</span>
        ) : null}
        {totalActorCount > 0 ? (
          <span className="text-[var(--color-text-tertiary)]">
            {runningActorCount}/{totalActorCount}
          </span>
        ) : null}
        <span className="inline-flex items-center gap-1.5">
          <span aria-hidden="true" className={`h-1.5 w-1.5 rounded-full ${connectionTone}`} />
          {sseStatus !== "connected" ? (
            <span>{t(sseStatus === "connecting" ? "reconnecting" : "disconnected")}</span>
          ) : null}
        </span>
      </div>
    </div>
  );
}
