import { useState } from "react";
import { ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import { Button } from "../../ui/button";
import { PillTabs } from "../../ui/pill-tabs";
import { LcdIcon } from "../../Icons";
import { SelectCombobox } from "../../SelectCombobox";
import { SettingsCard, SettingsNotice, SettingsRow, SettingsSwitch } from "./SettingsKit";
import { LocalAsrModels } from "./LocalAsrModels";
import { ExternalAsrSettings } from "./ExternalAsrSettings";
import type { useVoiceSecretarySettings } from "./useVoiceSecretarySettings";
import { inputClass } from "./types";

type SecretarySection = "capture" | "processing";

export function VoiceSecretarySettings({
  active,
  visible,
  form,
  leaveError,
  onAsrEditingChange,
  onModelsBusyChange,
}: {
  active: boolean;
  visible: boolean;
  form: ReturnType<typeof useVoiceSecretarySettings>;
  leaveError: string;
  onAsrEditingChange: (dirty: boolean, busy: boolean) => void;
  onModelsBusyChange: (busy: boolean) => void;
}) {
  const { t } = useTranslation("settings");
  const { t: tChat } = useTranslation("chat");
  const [subSection, setSubSection] = useState<SecretarySection>("capture");
  const preferences = form.preferences;
  const external = preferences.recognition_backend === "external_provider_asr";
  const local = preferences.recognition_backend === "assistant_service_local_asr";
  return (
    <section
      id="voice-settings-secretary-panel"
      role="tabpanel"
      hidden={!visible}
      aria-labelledby="voice-settings-tab-secretary"
      className="min-w-0"
    >
      {form.settingsLoadFailed && form.error && (
        <SettingsNotice tone="warning" role="alert">
          {form.error}
        </SettingsNotice>
      )}
      <PillTabs
        ariaLabel={t("voiceSettings.secretary")}
        idBase="voice-secretary-settings"
        value={subSection}
        onChange={setSubSection}
        items={[
          {
            id: "capture",
            label: t("voiceSettings.captureTitle"),
            content: (
              <SettingsCard
                title={t("voiceSettings.captureTitle")}
                description={
                  <>
                    {t("voiceSettings.captureHint")} {t("voiceSettings.preferencesAutoSaveHint")}
                  </>
                }
              >
                <SettingsRow label={t("assistants.recognitionBackend")}>
                  <SelectCombobox
                    ariaLabel={t("assistants.recognitionBackend")}
                    value={preferences.recognition_backend}
                    disabled={form.preferencesDisabled}
                    className={inputClass()}
                    items={(
                      [
                        "browser_asr",
                        "assistant_service_local_asr",
                        "external_provider_asr",
                      ] as const
                    ).map((value) => ({ value, label: t(`assistants.backends.${value}`) }))}
                    onChange={(value) =>
                      void form.savePreferences({
                        recognition_backend: value as typeof preferences.recognition_backend,
                      })
                    }
                  />
                </SettingsRow>
                <SettingsRow label={t("voiceSettings.defaultLanguage")}>
                  <SelectCombobox
                    ariaLabel={t("voiceSettings.defaultLanguage")}
                    value={preferences.recognition_language}
                    disabled={form.preferencesDisabled}
                    className={inputClass()}
                    items={Array.from(
                      new Set([
                        preferences.recognition_language,
                        "auto",
                        "mixed",
                        "zh-CN",
                        "en-US",
                        "ja-JP",
                        "ko-KR",
                        "fr-FR",
                        "de-DE",
                        "es-ES",
                      ]),
                    ).map((value) => ({
                      value,
                      label:
                        value === "auto"
                          ? tChat("voiceSecretaryLanguageAuto")
                          : value === "mixed"
                            ? tChat("voiceSecretaryLanguageMixed")
                            : value,
                    }))}
                    onChange={(value) => void form.savePreferences({ recognition_language: value })}
                  />
                </SettingsRow>
                <div className="py-3.5" hidden={!external}>
                  <ExternalAsrSettings
                    provider={preferences.external_asr_provider}
                    onProviderChange={(value) =>
                      void form.savePreferences({ external_asr_provider: value })
                    }
                    disabled={!active || !external || form.preferencesDisabled}
                    onConfigured={() => undefined}
                    onEditingStateChange={onAsrEditingChange}
                  />
                </div>
                <div className="py-3.5" hidden={!local}>
                  <LocalAsrModels
                    isActive={active && local}
                    busy={form.preferencesDisabled}
                    configuredModelId={preferences.service_model_id || undefined}
                    onBusyChange={onModelsBusyChange}
                  />
                </div>
              </SettingsCard>
            ),
          },
          {
            id: "processing",
            label: t("voiceSettings.processingTitle"),
            content: (
              <SettingsCard
                title={t("voiceSettings.processingTitle")}
                description={
                  <>
                    {t("voiceSettings.processingHint")} {t("voiceSettings.preferencesAutoSaveHint")}
                  </>
                }
              >
                <SettingsRow
                  label={t("assistants.documentAutoUpdateSwitch")}
                  labelId="secretary-auto-document-label"
                >
                  <SettingsSwitch
                    labelledBy="secretary-auto-document-label"
                    checked={preferences.auto_document_max_window_seconds !== null}
                    disabled={form.preferencesDisabled}
                    onChange={(checked) =>
                      void form.savePreferences({
                        auto_document_max_window_seconds: checked ? 300 : null,
                      })
                    }
                  />
                </SettingsRow>
                {preferences.auto_document_max_window_seconds !== null && (
                  <SettingsRow
                    label={t("assistants.documentUpdateInterval")}
                    htmlFor="secretary-document-interval"
                    help={t("assistants.documentUpdateIntervalEnabledHint")}
                  >
                    <div className="flex items-center gap-3">
                      <input
                        id="secretary-document-interval"
                        type="number"
                        required
                        aria-label={t("assistants.documentUpdateInterval")}
                        min={10}
                        max={300}
                        step={1}
                        className="h-9 w-28 rounded-lg border border-[var(--glass-border-subtle)] bg-[var(--color-bg-primary)] px-3 text-sm tabular-nums text-[var(--color-text-primary)]"
                        value={preferences.auto_document_max_window_seconds ?? 300}
                        onBlur={(event) => {
                          if (event.currentTarget.reportValidity())
                            void form.savePreferences({
                              auto_document_max_window_seconds: Number(event.currentTarget.value),
                            });
                        }}
                        onKeyDown={(event) => {
                          if (event.key === "Enter") event.currentTarget.blur();
                        }}
                        disabled={form.preferencesDisabled}
                        onChange={(event) =>
                          form.updatePreferences({
                            auto_document_max_window_seconds: Number(event.target.value),
                          })
                        }
                      />
                      <span className="text-xs text-[var(--color-text-muted)]">
                        {t("voiceSettings.seconds")}
                      </span>
                    </div>
                  </SettingsRow>
                )}
                <Collapsible className="py-3.5">
                  <CollapsibleTrigger className="group flex w-full items-center justify-between gap-2 border-0 bg-transparent p-0 text-left text-[13px] font-medium text-[var(--color-text-primary)]">
                    <span>{t("voiceSettings.workRules")}</span>
                    <LcdIcon
                      icon={ChevronDown}
                      glyph="chevron-down"
                      size={14}
                      aria-hidden="true"
                      className="text-[var(--color-text-muted)] transition-transform group-data-[open]:rotate-180"
                    />
                  </CollapsibleTrigger>
                  <CollapsiblePanel keepMounted className="p-0">
                    <p className="mt-2 text-xs leading-5 text-[var(--color-text-muted)]">
                      {t("voiceSettings.workRulesHint")}
                    </p>
                    <textarea
                      aria-label={t("voiceSettings.workRules")}
                      className={`${inputClass()} mt-3 min-h-40 resize-y font-mono text-xs leading-5`}
                      rows={7}
                      value={preferences.guidance || form.state?.default_guidance || ""}
                      disabled={form.preferencesDisabled}
                      onChange={(event) => form.updatePreferences({ guidance: event.target.value })}
                    />
                    <div className="mt-3 flex flex-wrap justify-end gap-2">
                      <Button
                        variant="ghost"
                        data-lcd-key
                        size="sm"
                        disabled={form.preferencesDisabled || !form.rulesChanged}
                        onClick={form.discardRules}
                      >
                        {t("voiceSettings.discardRules")}
                      </Button>
                      <Button
                        size="sm"
                        variant="secondary"
                        disabled={form.preferencesDisabled || !preferences.guidance}
                        onClick={() => form.updatePreferences({ guidance: "" })}
                      >
                        {t("assistants.resetDocumentUpdateInterval")}
                      </Button>
                      <Button
                        size="sm"
                        disabled={form.preferencesDisabled || !form.rulesChanged}
                        onClick={() =>
                          void form.savePreferences({ guidance: preferences.guidance })
                        }
                      >
                        {t("voiceSettings.saveRules")}
                      </Button>
                    </div>
                  </CollapsiblePanel>
                </Collapsible>
              </SettingsCard>
            ),
          },
        ]}
      />

      {(form.preferencesSaving || form.preferencesError || form.preferencesNotice) && (
        <div aria-live="polite" className="mt-4 space-y-2 text-xs leading-5">
          <p
            role={form.preferencesError ? "alert" : "status"}
            data-status-tone={form.preferencesError ? "error" : undefined}
            className={
              form.preferencesError
                ? "text-rose-600 dark:text-rose-300"
                : "text-[var(--color-text-muted)]"
            }
          >
            {form.preferencesSaving
              ? t("voiceSettings.saving")
              : form.preferencesError || form.preferencesNotice}
          </p>
          {form.preferencesError && (
            <Button
              variant="secondary"
              size="sm"
              disabled={form.preferencesDisabled}
              onClick={() => void form.retryPreferences()}
            >
              {t("voiceSettings.retryPreferences")}
            </Button>
          )}
        </div>
      )}
      {leaveError && (
        <p
          role="alert"
          className="mt-4 text-sm text-rose-600 dark:text-rose-300"
          data-status-tone="error"
        >
          {leaveError}
        </p>
      )}
    </section>
  );
}
