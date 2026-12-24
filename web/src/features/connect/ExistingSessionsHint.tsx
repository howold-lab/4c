import { useTranslation } from "react-i18next";
import { useUIStore } from "../../stores";

/**
 * Points from Group connections to adding running sessions as members. The sentence ends in the
 * link, so it is shown only to admins, who are the only ones able to add those members.
 */
export function ExistingSessionsHint({
  onOpen,
  variant = "inline",
}: {
  onOpen: () => void;
  variant?: "inline" | "footer";
}) {
  const { t } = useTranslation("layout");
  const canAdd = useUIStore((state) => state.isWebAdmin === true && !state.webReadOnly);
  if (!canAdd) return null;
  if (variant === "footer") {
    return (
      <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-1.5 border-t border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)]/35 px-4 py-3 text-xs text-[var(--color-text-secondary)] sm:px-7">
        <span>{t("groupConnections.membersStaySeparate")}</span>
        <button
          type="button"
          className="font-medium text-[var(--color-text-primary)] underline decoration-[var(--glass-border-subtle)] underline-offset-4 transition-colors hover:decoration-current"
          onClick={onOpen}
        >
          {t("groupConnections.useExistingSessions")}
        </button>
      </div>
    );
  }
  return (
    <p className="shrink-0 text-xs leading-relaxed text-[var(--color-text-tertiary)]">
      <span aria-hidden="true" className="mr-1 select-none opacity-70">
        ↳
      </span>
      {t("groupConnections.membersStaySeparate")}{" "}
      <button
        type="button"
        className="text-[var(--color-text-secondary)] underline underline-offset-2 hover:text-[var(--color-text-primary)]"
        onClick={onOpen}
      >
        {t("groupConnections.useExistingSessions")}
      </button>
    </p>
  );
}
