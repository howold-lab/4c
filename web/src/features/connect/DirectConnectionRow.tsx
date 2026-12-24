import { useState } from "react";
import { Info } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { LcdIcon } from "../../components/Icons";
import { DirectInvitationShare } from "./DirectPairingForms";
import { DirectActionDialog } from "./DirectActionDialog";
import {
  DIRECT_PERMANENT_EXPIRY,
  directRelationClosed,
  directRelationState,
  type DirectRelation,
} from "./directConnectionModel";

// Same dot language as the Connect sidebar: live, needs attention, or finished.
function stateDot(state: string, closed: boolean) {
  if (state === "online") return "bg-emerald-400";
  if (state === "connectionFailed") return "bg-[var(--color-accent-danger)]";
  if (closed) return "bg-[var(--color-text-tertiary)]";
  return "bg-[var(--color-accent-warning)]";
}

function stateTextTone(state: string, closed: boolean) {
  if (state === "online") return "text-emerald-600 dark:text-emerald-400";
  if (state === "connectionFailed") return "text-[var(--color-accent-danger)]";
  if (state === "needsApproval") return "text-[var(--color-accent-warning)] font-medium";
  if (closed) return "text-[var(--color-text-tertiary)]";
  return "text-[var(--color-text-secondary)]";
}

export function DirectConnectionRow({
  relation,
  invitation,
  busy,
  onAction,
}: {
  relation: DirectRelation;
  invitation?: string;
  busy: boolean;
  onAction: (action: string, id: string) => Promise<boolean>;
}) {
  const { t, i18n } = useTranslation("layout");
  const [confirmRevoke, setConfirmRevoke] = useState(false);
  const [showIdentity, setShowIdentity] = useState(false);
  const state = directRelationState(relation);
  const closed = directRelationClosed(relation);
  const canApprove = state === "needsApproval";
  const pending = relation.state === "invited" || relation.state === "pending";
  const sharing = state === "invited" && !!invitation;
  const hint = "text-xs leading-relaxed text-[var(--color-text-secondary)]";
  return (
    <li className="space-y-2 py-2.5">
      {!sharing && (
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
          <div className="flex min-w-0 flex-1 basis-36 items-center gap-2.5">
            <span
              aria-hidden="true"
              className={`h-2 w-2 shrink-0 rounded-full ${stateDot(state, closed)}`}
            />
            <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5">
              {relation.remote ? (
                <>
                  <span className="break-words text-sm font-medium text-[var(--color-text-primary)] [overflow-wrap:anywhere]">
                    {relation.remote.title}
                  </span>
                  <span className="break-words text-xs text-[var(--color-text-secondary)] [overflow-wrap:anywhere]">
                    {relation.remote.name}
                  </span>
                </>
              ) : (
                <span className="break-words text-sm font-medium text-[var(--color-text-primary)]">
                  {t("direct.waitingPeer")}
                </span>
              )}
            </div>
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            <span role="status" className={`text-xs ${stateTextTone(state, closed)}`}>
              {t(`direct.states.${state}`)}
            </span>
            {canApprove && (
              <Button
                size="sm"
                disabled={busy}
                onClick={() => void onAction("approve", relation.id)}
              >
                {t("direct.approve")}
              </Button>
            )}
            {relation.remote && (
              <Button
                type="button"
                size="iconSm"
                variant="ghost"
                aria-label={t("direct.identity")}
                aria-expanded={showIdentity}
                title={t("direct.identity")}
                className={
                  showIdentity
                    ? "h-7 w-7 bg-[var(--glass-tab-bg)] text-[var(--color-text-primary)]"
                    : "h-7 w-7 text-[var(--color-text-tertiary)] hover:text-[var(--color-text-primary)]"
                }
                onClick={() => setShowIdentity((open) => !open)}
              >
                <LcdIcon
                  icon={Info}
                  glyph="circle-info"
                  className="h-3.5 w-3.5"
                  aria-hidden="true"
                />
              </Button>
            )}
            <Button
              size="sm"
              variant="ghost"
              disabled={busy}
              className="h-7 min-h-7 px-2 text-xs text-[var(--color-text-secondary)] hover:text-[var(--color-accent-danger)]"
              onClick={() => setConfirmRevoke(true)}
            >
              {t(
                pending
                  ? relation.initiated
                    ? "direct.cancelRequest"
                    : "direct.cancelInvite"
                  : "direct.disconnect",
              )}
            </Button>
          </div>
        </div>
      )}
      {canApprove && <p className={`${hint} pl-[1.125rem]`}>{t("direct.approveHint")}</p>}
      {state === "pending" && <p className={`${hint} pl-[1.125rem]`}>{t("direct.pendingHint")}</p>}
      {state === "checkingApproval" && (
        <p className={`${hint} pl-[1.125rem]`}>{t("direct.checkingApprovalHint")}</p>
      )}
      {relation.error &&
        !relation.online &&
        !["revoked", "expired", "replaced"].includes(state) && (
          <div className="ml-[1.125rem] space-y-1 rounded-lg border border-[var(--color-accent-danger)]/20 bg-[var(--color-accent-danger)]/5 px-3 py-2 text-xs">
            <p className="leading-relaxed text-[var(--color-text-primary)]/90">
              {t("direct.connectionTrouble")}
            </p>
            <details className="text-[var(--color-text-secondary)]">
              <summary className="cursor-pointer select-none">{t("direct.errorDetails")}</summary>
              <p className="break-words pt-1 font-mono text-[11px]">{relation.error}</p>
            </details>
          </div>
        )}
      {state === "invited" && invitation && (
        <DirectInvitationShare
          key={invitation}
          text={invitation}
          framed={false}
          onDelete={() => setConfirmRevoke(true)}
        />
      )}
      {state === "invited" && !invitation && (
        <p className={`${hint} pl-[1.125rem]`}>{t("direct.invitationLost")}</p>
      )}
      {pending && !relation.expired && relation.expires_at && !invitation && (
        <p className={`${hint} pl-[1.125rem]`}>
          {relation.expires_at === DIRECT_PERMANENT_EXPIRY
            ? t("direct.neverExpires")
            : t("direct.expiresAt", {
                time: new Date(relation.expires_at).toLocaleString(i18n.language),
              })}
        </p>
      )}
      {relation.remote && showIdentity && (
        <div className="ml-[1.125rem] space-y-1 rounded-lg border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)]/45 px-3 py-2 font-mono text-[11px] text-[var(--color-text-secondary)]">
          <p className="break-all">
            {relation.local.name} · {relation.local.instance_id}
          </p>
          <p className="break-all">
            {relation.remote.name} · {relation.remote.instance_id}
          </p>
        </div>
      )}
      <DirectActionDialog
        open={confirmRevoke}
        busy={busy}
        title={t(
          pending
            ? relation.initiated
              ? "direct.cancelRequest"
              : "direct.cancelInvite"
            : "direct.disconnect",
        )}
        description={t(pending ? "direct.cancelPairHint" : "direct.revokeHint")}
        confirm={t("direct.confirm")}
        onClose={() => setConfirmRevoke(false)}
        onConfirm={() => onAction("revoke", relation.id)}
      />
    </li>
  );
}
