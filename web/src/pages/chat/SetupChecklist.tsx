// SetupChecklist renders the setup guidance steps.
import { classNames } from "../../utils/classNames";
import { useCopyFeedback } from "../../hooks/useCopyFeedback";
import { useTranslation } from "react-i18next";

export interface SetupChecklistProps {
  isDark: boolean;
  selectedGroupId: string;
  busy: string;
  needsScope: boolean;
  needsActors: boolean;
  needsStart: boolean;
  /** Every enabled member is a session in the user's own terminal here, and none is running. */
  needsNativeResume?: boolean;
  onAddAgent: () => void;
  onStartGroup: () => void;
  /** Opens the member page that names the session's state and its resume command. */
  onOpenNativeRecovery?: () => void;
  /** Compact mode is used above the message list. */
  variant?: "compact" | "full";
}

export function SetupChecklist({
  isDark: _isDark,
  selectedGroupId,
  busy,
  needsScope,
  needsActors,
  needsStart,
  needsNativeResume = false,
  onAddAgent,
  onStartGroup,
  onOpenNativeRecovery,
  variant = "compact",
}: SetupChecklistProps) {
  const isCompact = variant === "compact";
  const { t } = useTranslation("chat");
  const copyWithFeedback = useCopyFeedback();
  const attachCmd = `cccc attach . --group ${selectedGroupId}`;
  const copyKey = (
    <button
      type="button"
      className={classNames(
        "flex-shrink-0 rounded-lg px-2.5 py-1 min-h-[36px] flex items-center text-[11px] font-medium border transition-colors pointer-fine:min-h-8 pointer-fine:text-[13px]",
        "border-[var(--glass-border-subtle)] bg-transparent text-[var(--color-text-secondary)] hover:border-[var(--glass-border)] hover:bg-[var(--glass-bg-hover)] hover:text-[var(--color-text-primary)]",
      )}
      data-lcd-key
      onClick={() => {
        void copyWithFeedback(attachCmd, {
          successMessage: t("common:copied"),
          errorMessage: t("common:copyFailed"),
        });
      }}
    >
      {t("common:copy")}
    </button>
  );

  // Nothing to show.
  if (!needsScope && !needsActors && !needsStart && !needsNativeResume) {
    if (!isCompact) {
      return (
        <div className="mt-4 text-xs text-[var(--color-text-tertiary)]" data-status-tone="muted">
          {t("teamReady")}
        </div>
      );
    }
    return null;
  }

  const cardSurface = isCompact
    ? "border-[var(--glass-border-subtle)] bg-[var(--glass-panel-bg)]"
    : "border-[var(--glass-border-subtle)] bg-[var(--glass-panel-bg)]";

  return (
    <div
      className={classNames("space-y-2", isCompact && "chat-reading-width")}
      role="region"
      aria-label={t("setupChecklist")}
      data-setup-checklist={isCompact ? "compact" : "full"}
    >
      {/* Attach Scope: above the messages, the title and hint share one line and the
          command sits beside the copy key, like the other compact steps. */}
      {needsScope && isCompact && (
        <div
          className={classNames(
            "flex items-center justify-between gap-3 rounded-xl border px-3 py-2",
            cardSurface,
          )}
          data-setup-step
        >
          <div className="min-w-0">
            <div className="flex flex-wrap items-baseline gap-x-2 max-sm:flex-nowrap">
              <span className="shrink-0 text-xs font-medium text-[var(--color-text-primary)]">
                {t("attachProjectFolder")}
              </span>
              <span
                className="min-w-0 text-[11px] text-[var(--color-text-tertiary)] max-sm:truncate"
                data-status-tone="muted"
              >
                {t("attachProjectFolderHint")}
              </span>
            </div>
            <code
              className="block truncate text-[11px] text-[var(--color-text-secondary)]"
              title={attachCmd}
            >
              {attachCmd}
            </code>
          </div>
          {copyKey}
        </div>
      )}

      {needsScope && !isCompact && (
        <div
          className={classNames("rounded-2xl border p-4 text-left", cardSurface)}
          data-setup-step
        >
          <div className="text-xs font-semibold text-[var(--color-text-primary)]">
            {t("attachProjectFolder")}
          </div>
          <div
            className="mt-1 text-[11px] text-[var(--color-text-tertiary)]"
            data-status-tone="muted"
          >
            {t("attachProjectFolderHint")}
          </div>
          <div className="mt-2 flex items-center justify-between gap-2 text-[11px] text-[var(--color-text-tertiary)]">
            <code className="truncate text-[var(--color-text-secondary)]">{attachCmd}</code>
            {copyKey}
          </div>
        </div>
      )}

      {/* Add Agent */}
      {needsActors && (
        <div
          className={classNames(
            isCompact
              ? "flex items-center justify-between gap-3 rounded-xl border px-3 py-2"
              : "rounded-2xl border p-4 text-left",
            cardSurface,
          )}
          data-setup-step
        >
          <div className={isCompact ? "min-w-0" : ""}>
            <div className="text-xs font-medium text-[var(--color-text-primary)]">
              {isCompact ? t("addAgent") : ""}
            </div>
            {!isCompact && (
              <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                {t("addAgent")}
              </div>
            )}
            <div
              className={classNames(
                isCompact ? "text-[11px] truncate" : "mt-1 text-[11px]",
                "text-[var(--color-text-tertiary)]",
              )}
              data-status-tone="muted"
            >
              {t("addForemanFirst")}
            </div>
          </div>
          <button
            type="button"
            className={classNames(
              "flex-shrink-0 font-semibold border border-[var(--color-accent-primary)] bg-[var(--color-accent-primary)] text-[var(--color-text-inverse)] transition-opacity hover:opacity-90",
              isCompact
                ? "rounded-xl px-3 py-1.5 min-h-[36px] flex items-center text-[11px] pointer-fine:min-h-8 pointer-fine:text-[13px]"
                : "mt-3 w-full rounded-xl px-4 py-2 text-sm pointer-fine:min-h-9 pointer-fine:py-1.5",
            )}
            onClick={onAddAgent}
            data-lcd-primary
          >
            <span className="inline-block">{t("addAgentButton")}</span>
          </button>
        </div>
      )}

      {/* Resume native sessions: CCCC cannot start a session the user opened in a terminal. */}
      {needsNativeResume && (
        <div
          className={classNames(
            isCompact
              ? "flex items-center justify-between gap-3 rounded-xl border px-3 py-2"
              : "rounded-2xl border p-4 text-left",
            cardSurface,
          )}
          data-setup-step
        >
          <div className="min-w-0">
            <div
              className={classNames(
                isCompact ? "text-xs font-medium" : "text-xs font-semibold",
                "text-[var(--color-text-primary)]",
              )}
            >
              {t("resumeNativeSessions")}
            </div>
            <div
              className={classNames(
                isCompact ? "text-[11px]" : "mt-1 text-[11px]",
                "text-[var(--color-text-tertiary)]",
              )}
              data-status-tone="muted"
            >
              {t("resumeNativeSessionsHint")}
            </div>
          </div>
          {onOpenNativeRecovery && (
            <button
              type="button"
              className={classNames(
                "flex-shrink-0 rounded-lg px-2.5 py-1 min-h-[36px] flex items-center justify-center text-[11px] font-medium border transition-colors pointer-fine:min-h-8 pointer-fine:text-[13px]",
                isCompact ? "" : "mt-3 w-full",
                "border-[var(--glass-border-subtle)] bg-transparent text-[var(--color-text-secondary)] hover:border-[var(--glass-border)] hover:bg-[var(--glass-bg-hover)] hover:text-[var(--color-text-primary)]",
              )}
              data-lcd-key
              onClick={onOpenNativeRecovery}
            >
              {t("showResumeSteps")}
            </button>
          )}
        </div>
      )}

      {/* Start Group */}
      {needsStart && (
        <div
          className={classNames(
            isCompact
              ? "flex items-center justify-between gap-3 rounded-xl border px-3 py-2"
              : "rounded-2xl border p-4 text-left",
            cardSurface,
          )}
          data-setup-step
        >
          <div className={isCompact ? "min-w-0" : ""}>
            <div className="text-xs font-medium text-[var(--color-text-primary)]">
              {isCompact ? t("startGroup") : ""}
            </div>
            {!isCompact && (
              <div className="text-xs font-semibold text-[var(--color-text-primary)]">
                {t("startGroup")}
              </div>
            )}
            <div
              className={classNames(
                isCompact ? "text-[11px] truncate" : "mt-1 text-[11px]",
                "text-[var(--color-text-tertiary)]",
              )}
              data-status-tone="muted"
            >
              {t("launchAgents")}
            </div>
          </div>
          <button
            type="button"
            className={classNames(
              "flex-shrink-0 font-semibold border border-[var(--color-accent-primary)] bg-[var(--color-accent-primary)] text-[var(--color-text-inverse)] transition-opacity hover:opacity-90",
              isCompact
                ? "rounded-xl px-3 py-1.5 min-h-[36px] flex items-center text-[11px] pointer-fine:min-h-8 pointer-fine:text-[13px]"
                : "mt-3 w-full rounded-xl px-4 py-2 text-sm pointer-fine:min-h-9 pointer-fine:py-1.5",
              busy === "group-start" ? "opacity-60" : "",
            )}
            onClick={onStartGroup}
            disabled={busy === "group-start"}
            data-lcd-primary
          >
            <span className="inline-block">
              {busy === "group-start"
                ? t("starting")
                : isCompact
                  ? t("start")
                  : t("startGroupButton")}
            </span>
          </button>
        </div>
      )}
    </div>
  );
}
