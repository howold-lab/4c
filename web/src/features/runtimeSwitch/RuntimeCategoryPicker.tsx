import { useTranslation } from "react-i18next";
import { MODE_CHOICE_GROUP_CLASS, modeChoiceProps } from "../../components/modals/modeChoice";
import type { RuntimeCategory } from "./runtimeCategory";

export function RuntimeCategoryPicker({
  value,
  current,
  canSwitch,
  choices = current === "web" ? ["managed", "native", "web"] : ["managed", "native"],
  disabled,
  disabledReasons,
  onChange,
}: {
  value: RuntimeCategory;
  current: RuntimeCategory;
  canSwitch: boolean;
  choices?: readonly RuntimeCategory[];
  disabled?: boolean;
  disabledReasons?: Partial<Record<RuntimeCategory, string | undefined>>;
  onChange: (value: RuntimeCategory) => void;
}) {
  const { t } = useTranslation("actors");
  const unavailable = (choice: RuntimeCategory) =>
    !canSwitch && choice !== current && (choice === "native" || current === "native");
  return (
    <div data-actor-choice-panel>
      <div className="mb-2 text-xs font-medium text-[var(--color-text-muted)]">
        {t("runtimeSwitch.category")}
      </div>
      <div
        className={`${MODE_CHOICE_GROUP_CLASS} ${choices.length === 2 ? "grid-cols-2" : "grid-cols-3"}`}
        data-actor-choice-row
        role="group"
        aria-label={t("runtimeSwitch.category")}
      >
        {choices.map((choice) => {
          const reason = disabledReasons?.[choice];
          return (
            <button
              key={choice}
              type="button"
              {...modeChoiceProps(value === choice)}
              data-runtime-category={choice}
              disabled={disabled || unavailable(choice) || Boolean(reason)}
              title={reason || (unavailable(choice) ? t("runtimeSwitch.notAdmin") : undefined)}
              onClick={() => onChange(choice)}
            >
              <span>{t(`runtimeSwitch.${choice}`)}</span>
            </button>
          );
        })}
      </div>
      {!canSwitch ? (
        <p className="mt-2 text-xs text-[var(--color-text-muted)]">{t("runtimeSwitch.notAdmin")}</p>
      ) : null}
    </div>
  );
}
