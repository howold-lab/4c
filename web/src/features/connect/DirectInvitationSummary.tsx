import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link2, Trash2 } from "lucide-react";
import { LcdIcon } from "../../components/Icons";
import { Button } from "../../components/ui/button";
import { DIRECT_PERMANENT_EXPIRY } from "./directConnectionModel";

export type InvitationMetadata = {
  id: string;
  expires_at: string;
  reusable: boolean;
  address?: string;
  uses?: number;
  current?: boolean;
  expired?: boolean;
};

export function DirectInvitationSummary({
  invitation,
  expired,
  busy,
  deleteDisabled,
  currentAddress,
  actions,
  onDelete,
}: {
  invitation: InvitationMetadata;
  expired: boolean;
  busy: boolean;
  deleteDisabled: boolean;
  currentAddress?: string;
  actions?: ReactNode;
  onDelete?: () => void;
}) {
  const { t, i18n } = useTranslation("layout");
  const expiryLabel = expired
    ? t("direct.expiredHint")
    : invitation.expires_at === DIRECT_PERMANENT_EXPIRY
      ? t("direct.neverExpires")
      : t("direct.expiresAt", {
          time: new Date(invitation.expires_at).toLocaleString(i18n.language, {
            dateStyle: "medium",
            timeStyle: "short",
          }),
        });
  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
        <div className="flex min-w-0 flex-1 basis-60 items-center gap-2.5">
          <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)] text-[var(--color-text-secondary)]">
            <LcdIcon icon={Link2} glyph="link" className="h-4 w-4" aria-hidden="true" />
          </span>
          <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
            <p className="text-sm font-medium text-[var(--color-text-primary)]">
              {t(invitation.reusable ? "direct.reusableInvitation" : "direct.legacyInvitation")}
            </p>
            <span
              className={
                expired
                  ? "inline-flex items-center rounded-full bg-[var(--color-accent-danger)]/10 px-2 py-0.5 text-[11px] font-medium text-[var(--color-accent-danger)]"
                  : "inline-flex items-center rounded-full border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)] px-2 py-0.5 text-[11px] text-[var(--color-text-secondary)]"
              }
            >
              {expiryLabel}
            </span>
            {typeof invitation.uses === "number" && (
              <span
                className="text-xs tabular-nums text-[var(--color-text-secondary)]"
                title={t("direct.keyUsageHint")}
                aria-label={t("direct.invitationUses", { count: invitation.uses })}
              >
                {t("direct.invitationUses", { count: invitation.uses })}
              </span>
            )}
          </div>
        </div>
        {(actions || onDelete) && (
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            {actions}
            {onDelete && (
              <Button
                variant="ghost"
                size="iconSm"
                aria-label={t(
                  invitation.reusable ? "direct.deleteInvitation" : "direct.cancelInvite",
                )}
                disabled={busy || deleteDisabled}
                title={deleteDisabled ? t("direct.keyRevocationUpgrade") : undefined}
                className="text-[var(--color-text-secondary)] hover:text-[var(--color-accent-danger)]"
                onClick={onDelete}
              >
                <LcdIcon icon={Trash2} glyph="trash" className="h-4 w-4" aria-hidden="true" />
              </Button>
            )}
          </div>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-xs text-[var(--color-text-secondary)] sm:pl-[2.625rem]">
        {invitation.address && (
          <span className="break-all" title={t("direct.invitationAddress")}>
            <bdi dir="ltr" className="font-mono text-[var(--color-text-primary)]/85">
              {invitation.address}
            </bdi>
          </span>
        )}
        {invitation.address && (
          <span aria-hidden="true" className="text-[var(--color-text-tertiary)]">
            ·
          </span>
        )}
        <span className="font-mono text-[var(--color-text-tertiary)]" title={invitation.id}>
          KEY {invitation.id.slice(-12)}
        </span>
        <span aria-hidden="true" className="text-[var(--color-text-tertiary)]">
          ·
        </span>
        <span className="text-[var(--color-text-tertiary)]">
          {t(invitation.reusable ? "direct.reusableHint" : "direct.legacyHint")}
        </span>
      </div>
      {invitation.address && currentAddress && invitation.address !== currentAddress && (
        <p
          role="status"
          className="break-words text-xs text-[var(--color-accent-warning)] sm:pl-[2.625rem]"
        >
          {t("direct.invitationAddressChanged", { address: currentAddress })}
        </p>
      )}
    </div>
  );
}
