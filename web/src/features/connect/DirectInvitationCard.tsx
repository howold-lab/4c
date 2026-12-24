import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, ChevronDown, Copy } from "lucide-react";
import { LcdIcon } from "../../components/Icons";
import { Button } from "../../components/ui/button";
import { Textarea } from "../../components/ui/textarea";
import { classNames } from "../../utils/classNames";
import { copyTextToClipboard } from "../../utils/copy";
import {
  readDirectInvitation,
  directInvitationExpired,
  DIRECT_PERMANENT_EXPIRY,
} from "./directConnectionModel";
import "./directInvitationInput.css";

import { DirectInvitationSummary, type InvitationMetadata } from "./DirectInvitationSummary";

/** The bearer is read only after Copy or Show; polling supplies metadata only. */
export function DirectInvitationCard({
  invitation,
  cachedText = "",
  currentAddress,
  busy = false,
  framed = true,
  onRead,
  onDelete,
  deleteDisabled = false,
}: {
  invitation: InvitationMetadata;
  cachedText?: string;
  currentAddress?: string;
  busy?: boolean;
  framed?: boolean;
  onRead: () => Promise<string | null>;
  onDelete?: () => void;
  deleteDisabled?: boolean;
}) {
  const { t } = useTranslation("layout");
  const [value, setValue] = useState("");
  const [revealed, setRevealed] = useState(false);
  const [pending, setPending] = useState<"copy" | "show" | null>(null);
  const [copy, setCopy] = useState<"idle" | "copied" | "failed">("idle");
  const field = useRef<HTMLTextAreaElement>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const expired =
    invitation.expired ||
    invitation.current === false ||
    directInvitationExpired(invitation.expires_at);
  const unavailable = busy || !!pending || expired;
  const read = async () => {
    const text = cachedText || value || (await onRead());
    if (!mounted.current) return null;
    const preview = text ? readDirectInvitation(text) : null;
    if (
      !text ||
      !preview ||
      preview.id !== invitation.id ||
      (invitation.address && preview.address !== invitation.address) ||
      !!preview.reusable !== invitation.reusable ||
      directInvitationExpired(preview.expires_at) ||
      !!preview.permanent !== (invitation.expires_at === DIRECT_PERMANENT_EXPIRY) ||
      (!preview.permanent && Date.parse(preview.expires_at) !== Date.parse(invitation.expires_at))
    ) {
      setCopy("failed");
      return null;
    }
    setValue(text);
    return text;
  };

  // Older status responses lack the saved address. Use only matching text already obtained by an explicit action.
  const preview =
    !invitation.address && (cachedText || value) ? readDirectInvitation(cachedText || value) : null;
  const address =
    invitation.address ?? (preview?.id === invitation.id ? preview.address : undefined);
  const actionButtons = (
    <>
      <Button
        data-direct-copy
        variant="outline"
        size="sm"
        disabled={unavailable}
        className="gap-1.5"
        onClick={async () => {
          setPending("copy");
          setCopy("idle");
          const text = await read();
          if (text && mounted.current) {
            const ok = await copyTextToClipboard(text, revealed ? field.current : undefined);
            if (mounted.current) {
              setCopy(ok ? "copied" : "failed");
              if (!ok) setRevealed(true);
            }
          }
          if (mounted.current) setPending(null);
        }}
      >
        <LcdIcon
          icon={copy === "copied" ? Check : Copy}
          glyph="copy"
          className="h-3.5 w-3.5"
          aria-hidden="true"
        />
        {t(
          pending === "copy"
            ? "direct.copying"
            : copy === "copied"
              ? "direct.copied"
              : "direct.copy",
        )}
      </Button>
      <Button
        variant="ghost"
        size="sm"
        disabled={unavailable && !revealed}
        aria-expanded={revealed}
        className="gap-1"
        onClick={async () => {
          if (revealed) {
            setRevealed(false);
            return;
          }
          setPending("show");
          setCopy("idle");
          if (await read()) setRevealed(true);
          if (mounted.current) setPending(null);
        }}
      >
        {t(revealed ? "direct.hideInvitation" : "direct.showInvitation")}
        <LcdIcon
          icon={ChevronDown}
          glyph="chevron-down"
          aria-hidden="true"
          className={classNames(
            "h-3.5 w-3.5 transition-transform motion-reduce:transition-none",
            revealed && "rotate-180",
          )}
        />
      </Button>
    </>
  );
  return (
    <div
      className={classNames(
        "min-w-0 space-y-2.5",
        framed &&
          "rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)]/35 px-3.5 py-3",
      )}
    >
      <DirectInvitationSummary
        invitation={{ ...invitation, address }}
        currentAddress={currentAddress}
        expired={expired}
        busy={busy || !!pending}
        deleteDisabled={deleteDisabled}
        actions={actionButtons}
        onDelete={onDelete}
      />
      <Textarea
        ref={field}
        hidden={!revealed}
        aria-label={t("direct.invitation")}
        rows={3}
        readOnly
        value={cachedText || value}
        className="direct-invitation-input w-full font-mono text-xs"
        onFocus={(event) => event.currentTarget.select()}
      />
      {copy === "copied" && (
        <span className="sr-only" role="status">
          {t("direct.copied")}
        </span>
      )}
      {copy === "failed" && (
        <p role="alert" className="text-xs text-[var(--color-accent-danger)] sm:pl-[2.625rem]">
          {t(value || cachedText ? "direct.copyFailed" : "direct.actionFailed")}
        </p>
      )}
    </div>
  );
}
