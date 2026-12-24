import { KeyRound } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import type { SharedKey } from "./sharedGroupApi";

const SHORT_DATE: Intl.DateTimeFormatOptions = {
  month: "numeric",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
};

/** 一把邀请密钥：编号、用量与到期，右侧是可执行的操作；失效的密钥淡化显示原因。 */
export function InviteKeyRow({
  invite,
  busy,
  canCopy,
  resetDone,
  onCopy,
  onReset,
  onRevoke,
}: {
  invite: SharedKey;
  busy: boolean;
  /** 共享文件夹就绪后才能复制或重置，避免发出不带项目的邀请。 */
  canCopy: boolean;
  resetDone: boolean;
  onCopy: () => void;
  onReset: () => void;
  onRevoke: () => void;
}) {
  const { t } = useTranslation("layout");
  const status = invite.copy_status;
  const revoked = invite.revoked || status === "revoked";
  const usable = !revoked && (status === "ready" || status === "legacy");
  // 已失效的原因；旧服务不支持复制时提示更新。
  const reason = revoked
    ? "shared.revoked"
    : status === "expired"
      ? "shared.expired"
      : status === "exhausted"
        ? "shared.exhausted"
        : usable
          ? ""
          : "shared.updateToCopy";
  const usage = invite.max_uses
    ? t("shared.usedOf", { used: invite.uses, count: invite.max_uses })
    : t("shared.used", { count: invite.uses });
  const expiry =
    invite.expires_at === "never"
      ? t("shared.neverExpires")
      : t("shared.expires", {
          at: new Date(invite.expires_at).toLocaleString(undefined, SHORT_DATE),
        });

  return (
    <li
      className={`flex min-h-11 flex-wrap items-center gap-x-3 gap-y-1.5 py-2 text-sm ${usable ? "" : "opacity-65"}`}
    >
      <div className="flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-0.5">
        <span
          className={`flex shrink-0 items-center gap-1.5 font-mono text-[13px] ${usable ? "font-medium text-[var(--color-text-primary)]" : "text-[var(--color-text-secondary)]"}`}
        >
          <KeyRound aria-hidden="true" size={14} className="text-[var(--color-text-muted)]" />
          {invite.key_id.slice(4, 12)}
        </span>
        <span className="text-xs text-[var(--color-text-secondary)]">
          {usage} · {expiry}
        </span>
      </div>
      <div className="ml-auto flex items-center gap-1.5">
        {reason && (
          <span className="rounded-md bg-[var(--glass-tab-bg)] px-2 py-0.5 text-xs text-[var(--color-text-secondary)]">
            {t(reason)}
          </span>
        )}
        {resetDone && (
          <span role="status" className="text-xs text-[var(--color-text-secondary)]">
            {t("shared.resetDone")}
          </span>
        )}
        {usable && (
          <Button
            size="sm"
            variant="secondary"
            disabled={busy || !canCopy || status !== "ready"}
            onClick={onCopy}
          >
            {t("shared.copy")}
          </Button>
        )}
        {usable && status === "legacy" && (
          <Button size="sm" variant="secondary" disabled={busy || !canCopy} onClick={onReset}>
            {t("shared.reset")}
          </Button>
        )}
        {!revoked && (
          <Button size="sm" variant="ghost" disabled={busy} onClick={onRevoke}>
            {t("shared.revoke")}
          </Button>
        )}
      </div>
    </li>
  );
}
