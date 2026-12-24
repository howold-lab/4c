import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TextScale, Theme } from "../../types";
import { normalizeLanguageCode } from "../../i18n/languages";
import { getTextScaleLabel, TEXT_SCALE_OPTIONS } from "../../utils/textScale";
import { SegmentedChoice, type SegmentedOption } from "../ui/segmented-choice";
import {
  setStatusBarItem,
  STATUS_BAR_ITEMS,
  useStatusBarPrefs,
  type StatusBarItem,
} from "../../features/hostStatus/statusBarPrefs";
import { CheckIcon, ChevronDownIcon } from "../Icons";

const STATUS_BAR_ITEM_LABEL: Record<StatusBarItem, string> = {
  memory: "statusBarMemory",
  cpu: "statusBarCpu",
  disk: "statusBarDisk",
};

export interface AppearancePreferencesProps {
  theme: Theme;
  textScale: TextScale;
  onThemeChange: (theme: Theme) => void;
  onTextScaleChange: (scale: TextScale) => void;
  /** Offers the status bar readings: only to a viewer who can read the CCCC host. */
  statusBarChoices?: boolean;
}

/** One preference as a labelled segmented choice: every option visible, one tap applies it. */
function AppearanceChoice<Value extends string | number>({
  name,
  label,
  value,
  options,
  onChange,
  className = "",
}: {
  name: "theme" | "textScale" | "language";
  label: string;
  value: Value;
  options: SegmentedOption<Value>[];
  onChange: (value: Value) => void;
  className?: string;
}) {
  const labelId = useId();
  return (
    <div className={`flex flex-col gap-1.5 px-2 pt-1 pb-2 ${className}`}>
      <span id={labelId} className="text-[13px] text-[var(--color-text-secondary)]">
        {label}
      </span>
      <SegmentedChoice<Value>
        labelledBy={labelId}
        value={value}
        options={options}
        onChange={onChange}
        data-appearance-choice={name}
      />
    </div>
  );
}

export function AppearancePreferences({
  theme,
  textScale,
  onThemeChange,
  onTextScaleChange,
  statusBarChoices = false,
}: AppearancePreferencesProps) {
  const { t, i18n } = useTranslation(["layout", "common"]);
  const statusBar = useStatusBarPrefs();
  const statusBarLabelId = useId();
  // Theme and language stay in view; the choices people set once and leave fold behind
  // one key after them, so opening it moves nothing above, and every opening of the menu
  // starts folded.
  const [moreOpen, setMoreOpen] = useState(false);
  const moreId = useId();
  return (
    <fieldset className="min-w-0" data-appearance-preferences>
      <legend className="px-2 pt-1.5 pb-1 text-xs font-semibold text-[var(--color-text-tertiary)]">
        {t("appearanceSection")}
      </legend>
      <AppearanceChoice<Theme>
        name="theme"
        label={t("themeLabel")}
        value={theme}
        onChange={onThemeChange}
        options={[
          { value: "light", label: t("themeLight") },
          { value: "dark", label: t("themeDark") },
          { value: "system", label: t("themeSystem") },
        ]}
      />
      <AppearanceChoice
        name="language"
        label={t("common:language")}
        value={normalizeLanguageCode(i18n.resolvedLanguage ?? i18n.language)}
        onChange={(language) => void i18n.changeLanguage(language)}
        options={[
          { value: "zh", label: "中文" },
          { value: "en", label: "English" },
          { value: "ja", label: "日本語" },
        ]}
      />
      <button
        type="button"
        className="flex min-h-10 w-full items-center gap-2.5 rounded-[10px] px-2 text-left text-[13px] text-[var(--color-text-secondary)] hover:bg-[var(--glass-tab-bg)] focus-visible:outline-2 pointer-coarse:min-h-11"
        aria-expanded={moreOpen}
        aria-controls={moreId}
        onClick={() => setMoreOpen((open) => !open)}
        data-appearance-more
      >
        <span className="flex-1">{t("moreAppearanceSettings")}</span>
        <ChevronDownIcon
          size={14}
          aria-hidden="true"
          className={`shrink-0 text-[var(--color-text-tertiary)] ${moreOpen ? "rotate-180" : ""}`}
        />
      </button>
      <div id={moreId} hidden={!moreOpen}>
        {/* Each key shows or hides one reading; the reading order stays fixed. */}
        {statusBarChoices ? (
          <div className="flex flex-col gap-1.5 px-2 pt-1 pb-2">
            <span id={statusBarLabelId} className="text-[13px] text-[var(--color-text-secondary)]">
              {t("statusBarLabel")}
            </span>
            <div
              role="group"
              aria-labelledby={statusBarLabelId}
              data-statusbar-items
              className="grid gap-1.5"
              style={{ gridTemplateColumns: `repeat(${STATUS_BAR_ITEMS.length}, minmax(0, 1fr))` }}
            >
              {STATUS_BAR_ITEMS.map((item) => {
                const shown = statusBar.items.includes(item);
                return (
                  <button
                    key={item}
                    type="button"
                    aria-pressed={shown}
                    onClick={() => setStatusBarItem(item, !shown)}
                    className={`inline-flex h-[30px] min-w-0 items-center justify-center gap-1 rounded-lg border px-2 text-xs transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--color-text-secondary)] pointer-fine:h-8 pointer-coarse:h-10 ${
                      shown
                        ? "border-[var(--preview-selected-border)] bg-[var(--preview-selected-bg)] font-medium text-[var(--color-text-primary)]"
                        : "border-[var(--glass-border-subtle)] bg-transparent text-[var(--color-text-tertiary)] hover:border-[var(--glass-border)] hover:bg-[var(--glass-tab-bg)] hover:text-[var(--color-text-primary)]"
                    }`}
                  >
                    {shown ? (
                      <CheckIcon size={12} className="shrink-0 opacity-80" aria-hidden="true" />
                    ) : null}
                    <span className="truncate">{t(STATUS_BAR_ITEM_LABEL[item])}</span>
                  </button>
                );
              })}
            </div>
          </div>
        ) : null}
        <AppearanceChoice<TextScale>
          name="textScale"
          label={t("textSizeLabel")}
          value={textScale}
          onChange={onTextScaleChange}
          options={TEXT_SCALE_OPTIONS.map((scale) => ({
            value: scale,
            label: getTextScaleLabel(scale),
          }))}
        />
      </div>
    </fieldset>
  );
}
