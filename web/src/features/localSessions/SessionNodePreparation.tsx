import { useState } from "react";
import { ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { LcdIcon } from "../../components/Icons";
import { Button } from "../../components/ui/button";
import { SelectMenu } from "../../components/ui/select-menu";
import { Textarea } from "../../components/ui/textarea";
import type { SessionNodeDevice } from "../../services/api/sessionNodes";
import type { LocalSessionSource } from "../../types";
import { classNames } from "../../utils/classNames";
import { SessionCommand } from "./SessionCommand";
import { SessionNodeProgress } from "./SessionNodeProgress";
import type { useSessionNodeTicket } from "./useSessionNodeTicket";

/** The installer for macOS and Linux; Windows follows the install guide. */
const INSTALL_COMMAND = "curl -fsSL https://dweb-channel.github.io/4c/install.sh | sh";
const INSTALL_GUIDE_URL =
  "https://dweb-channel.github.io/4c/guide/getting-started/#website-installer-recommended";

const RUNTIME_LABELS: Record<LocalSessionSource["runtime"], string> = {
  codex: "Codex",
  claude: "Claude Code",
  pi: "Pi",
  opencode: "OpenCode",
};

export function SessionNodePreparation({
  invitation,
  supportedRuntimes,
  ticketError = "",
  busy,
  directoryHintKey,
  devices = [],
}: {
  invitation: ReturnType<typeof useSessionNodeTicket>;
  supportedRuntimes: LocalSessionSource["runtime"][];
  ticketError?: string;
  busy: boolean;
  /** Where the paired computer's sessions appear next: the picker list or a group's Add Agent. */
  directoryHintKey: string;
  /** The paired computers, read again every few seconds: one that connects shows step 3. */
  devices?: SessionNodeDevice[];
}) {
  const { t, i18n } = useTranslation("layout");
  const runtimes = supportedRuntimes;
  const [chosenRuntime, setRuntime] = useState<LocalSessionSource["runtime"]>(
    runtimes[0] || "codex",
  );
  const runtime: LocalSessionSource["runtime"] | undefined = runtimes.includes(chosenRuntime)
    ? chosenRuntime
    : runtimes[0];
  const [revealedTicket, setRevealedTicket] = useState<string | null>(null);
  const { ticket, ticketExpired, creating, copying, copied, copy, create } = invitation;
  const hasCurrentTicket = !!ticket && !ticketExpired;
  const ticketVisible = hasCurrentTicket && revealedTicket === ticket.ticket;
  // The computers already connected when this ticket was made; one that connects after it is
  // the computer being paired (or one reconnecting, which has joined all the same).
  const [baseline, setBaseline] = useState<{ ticket: string; connected: Set<string> } | null>(null);
  if (ticket && baseline?.ticket !== ticket.ticket)
    setBaseline({
      ticket: ticket.ticket,
      connected: new Set(devices.filter((d) => d.connected).map((d) => d.node_id)),
    });
  const joined = ticket
    ? devices.find(
        (d) =>
          d.connected && baseline?.ticket === ticket.ticket && !baseline.connected.has(d.node_id),
      )
    : undefined;

  return (
    <section aria-label={t("sessionNodes.prepareTitle")} aria-busy={busy} className="min-w-0">
      <SessionNodeProgress step={joined ? 3 : hasCurrentTicket ? 2 : 1} />
      <div className="space-y-3">
        <div>
          <h3 className="text-base font-semibold">{t("sessionNodes.runRemote")}</h3>
          <p className="mt-1 text-sm leading-relaxed text-[var(--color-text-secondary)]">
            {t("sessionNodes.prepareHint")}
          </p>
          <p className="mt-1 text-xs leading-relaxed text-[var(--color-text-secondary)]">
            {t("sessionNodes.scopeHint")}
          </p>
        </div>
        {runtime && (
          <>
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              <span className="text-sm text-[var(--color-text-secondary)]">
                {t("sessionNodes.enableApp")}
              </span>
              <SelectMenu
                ariaLabel={t("sessionNodes.enableApp")}
                value={runtime}
                onChange={(value) => setRuntime(value as LocalSessionSource["runtime"])}
                disabled={busy}
                options={runtimes.map((value) => ({
                  value,
                  label: RUNTIME_LABELS[value] || value,
                }))}
                className="min-h-10 max-sm:min-h-11 max-w-full text-sm"
              />
            </div>
            <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
              {t("sessionNodes.runtimeHint")}
            </p>
            <details className="text-sm">
              <summary className="cursor-pointer py-1 text-[var(--color-text-secondary)]">
                {t("sessionNodes.installTitle")}
              </summary>
              <div className="space-y-2 pt-1">
                <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  {t("sessionNodes.installHint")}{" "}
                  <a
                    href={INSTALL_GUIDE_URL}
                    target="_blank"
                    rel="noreferrer"
                    className="underline underline-offset-2 hover:text-[var(--color-text-primary)]"
                  >
                    {t("sessionNodes.installGuide")}
                  </a>
                </p>
                <SessionCommand
                  emphasis="secondary"
                  command={INSTALL_COMMAND}
                  copyLabel={t("sessionNodes.copyInstallCommand")}
                  disabled={busy}
                />
              </div>
            </details>
            <SessionCommand
              key={runtime}
              emphasis="secondary"
              command={`cccc sessions node connect --runtime ${runtime} --ticket-stdin`}
              copyLabel={t("sessionNodes.copyConnectCommand")}
              disabled={busy}
            />
            <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
              {t(`sessionNodes.requirements.${runtime}`)}
            </p>
          </>
        )}
        <div className="space-y-2 border-t border-[var(--glass-border-subtle)] pt-3">
          <p className="text-sm leading-relaxed text-[var(--color-text-secondary)]">
            {t("sessionNodes.ticketGenerateHint")}
          </p>
          <div className="flex flex-wrap gap-2">
            <Button
              type="button"
              className="min-h-10 max-sm:min-h-11 whitespace-normal text-sm"
              disabled={busy || !runtime}
              title={hasCurrentTicket && copied && !busy ? t("sessionNodes.copyTicket") : undefined}
              onClick={() => void copy()}
            >
              {t(
                creating
                  ? "sessionNodes.preparing"
                  : copying
                    ? "sessionNodes.copyingTicket"
                    : hasCurrentTicket
                      ? copied
                        ? "common:copied"
                        : "sessionNodes.copyTicket"
                      : "sessionNodes.create",
              )}
            </Button>
            {hasCurrentTicket && (
              <>
                <Button
                  type="button"
                  variant="outline"
                  className="min-h-10 max-sm:min-h-11 whitespace-normal text-sm"
                  disabled={busy}
                  onClick={() => {
                    setRevealedTicket(null);
                    void create();
                  }}
                >
                  {t("sessionNodes.createAnother")}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  aria-expanded={ticketVisible}
                  className="min-h-10 max-sm:min-h-11 gap-1.5 whitespace-normal text-sm"
                  disabled={busy}
                  onClick={() => setRevealedTicket(ticketVisible ? null : ticket.ticket)}
                >
                  {t(ticketVisible ? "sessionNodes.hideTicket" : "sessionNodes.showTicket")}
                  <LcdIcon
                    icon={ChevronDown}
                    glyph="chevron-down"
                    aria-hidden="true"
                    className={classNames(
                      "h-4 w-4 transition-transform motion-reduce:transition-none",
                      ticketVisible && "rotate-180",
                    )}
                  />
                </Button>
              </>
            )}
          </div>
          {ticketError && (
            <p role="alert" className="text-sm text-[var(--color-accent-danger)]">
              {ticketError}
            </p>
          )}
          {ticketVisible && hasCurrentTicket && ticket && (
            <Textarea
              aria-label={t("sessionNodes.ticketLabel")}
              rows={3}
              readOnly
              value={ticket.ticket}
              className="w-full break-all font-mono text-xs"
              onFocus={(event) => event.currentTarget.select()}
            />
          )}
          {copied && hasCurrentTicket && (
            <p role="status" className="text-xs text-[var(--color-text-secondary)]">
              {t("sessionNodes.ticketCopiedHint")}
            </p>
          )}
          {ticket && (
            <p role="status" className="text-xs text-[var(--color-text-secondary)]">
              {ticketExpired
                ? t("sessionNodes.ticketExpired")
                : t("sessionNodes.expires", {
                    time: new Date(ticket.expires_at).toLocaleTimeString(i18n.language),
                  })}
            </p>
          )}
          {joined ? (
            <p role="status" className="text-sm font-medium text-[var(--color-text-primary)]">
              {t("sessionNodes.joined", { name: joined.name || joined.node_id })}
            </p>
          ) : null}
          {ticket && (
            <p className="text-xs text-[var(--color-text-secondary)]">
              {joined && runtime ? t(`sessionNodes.joinedNext.${runtime}`) + " " : ""}
              {t(directoryHintKey)}
            </p>
          )}
        </div>
      </div>
    </section>
  );
}
