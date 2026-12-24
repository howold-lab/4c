import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useModalA11y } from "../../../hooks/useModalA11y";
import { VoiceRuntimeProfileActions } from "../../../features/voice/VoiceRuntimeProfileActions";
import { secretaryReadinessIssue } from "../../../features/voice/secretaryReadiness";
import { secretaryRuntimes } from "../../../features/voice/voiceRuntimeOptions";
import { Button } from "../../ui/button";
import { ModalFrame } from "../ModalFrame";
import { StructuredRuntimeSettingsFields } from "../StructuredRuntimeSettingsFields";
import { SettingsNotice, SettingsSaveBar } from "./SettingsKit";
import { useVoiceSecretarySettings } from "./useVoiceSecretarySettings";

export function SecretaryRuntimeEditor({
  isDark,
  onSaved,
  onClose,
}: {
  isDark: boolean;
  onSaved?: () => void;
  onClose: () => void;
}) {
  const { t } = useTranslation("settings");
  const form = useVoiceSecretarySettings(true, onSaved);
  const [profileEditing, setProfileEditing] = useState(false);
  const held = form.saving || form.profileSaving || profileEditing;
  const hasRuntimeDraft = form.runtimeChanged || !!form.backlogAction;
  const close = () => {
    if (held || (hasRuntimeDraft && !window.confirm(t("voiceSettings.discardChanges")))) return;
    onClose();
  };
  const { modalRef } = useModalA11y(true, close);
  const effectiveRuntime =
    form.mode === "profile" ? form.selectedProfile?.runtime : form.settings.runtime;
  const secretaryIssue = secretaryReadinessIssue(form.state);
  return (
    <ModalFrame
      isDark={isDark}
      onClose={close}
      closeDisabled={held}
      titleId="secretary-runtime-title"
      title={
        <h2
          id="secretary-runtime-title"
          className="text-base font-semibold text-[var(--color-text-primary)]"
        >
          {t("voiceSettings.editSecretary")}
        </h2>
      }
      headerActions={
        <Button
          size="sm"
          variant="ghost"
          disabled={form.editingDisabled}
          onClick={() => void form.load()}
        >
          {t("voiceSettings.refresh")}
        </Button>
      }
      closeAriaLabel={t("common:close")}
      panelClassName="w-full max-w-4xl max-h-[100dvh] sm:max-h-[calc(100dvh-5rem)]"
      modalRef={modalRef}
    >
      <div
        className="@container/settings min-h-0 flex-1 space-y-4 overflow-auto px-4 pt-4 [--color-text-muted:var(--color-text-secondary)] [overflow-wrap:anywhere] sm:px-6 sm:pt-6"
        data-secretary-runtime-editor
      >
        <StructuredRuntimeSettingsFields
          form={form}
          role="secretary"
          allowUnconfigured
          availableRuntimes={secretaryRuntimes}
          runtimeHint={t("voiceSettings.runtimeHint")}
          commandHint={t("voiceSettings.commandHint")}
        />
        {effectiveRuntime === "claude" && (
          <SettingsNotice tone="info" className="text-xs text-[var(--color-text-secondary)]">
            {t("voiceSettings.claudeTrustHint")}
          </SettingsNotice>
        )}
        {secretaryIssue && secretaryIssue.code !== "not_configured" && (
          <SettingsNotice tone="warning" role="status">
            <span>{t(secretaryIssue.titleKey)}</span>
            {secretaryIssue.detail && <span className="block">{secretaryIssue.detail}</span>}
          </SettingsNotice>
        )}
        {!!form.state?.invalid_sources && (
          <SettingsNotice tone="warning" role="status">
            {t("voiceSettings.sourcesInvalid", { count: form.state.invalid_sources })}
          </SettingsNotice>
        )}
        {form.configured && !!form.state?.backlog_sources && (
          <fieldset
            className="space-y-2 border-t border-[var(--glass-border-subtle)] pt-4"
            disabled={form.preferencesDisabled}
          >
            <legend className="text-sm font-medium">
              {t("voiceSettings.backlogTitle", { count: form.state?.backlog_sources })}
            </legend>
            <p className="text-xs leading-5 text-[var(--color-text-muted)]">
              {t("voiceSettings.backlogHint")}
            </p>
            {(["process", "hold"] as const).map((action) => (
              <label key={action} className="flex items-start gap-2 text-xs leading-5">
                <input
                  type="radio"
                  name="secretary-backlog"
                  className="mt-1"
                  checked={form.backlogAction === action}
                  onChange={() => form.setBacklogAction(action)}
                />
                {t(
                  action === "process"
                    ? "voiceSettings.processBacklog"
                    : "voiceSettings.holdBacklog",
                )}
              </label>
            ))}
            {!form.runtimeChanged ? (
              <Button size="sm" disabled={form.saveDisabled} onClick={() => void form.save()}>
                {t("voiceSettings.applyBacklog")}
              </Button>
            ) : (
              <p className="text-xs leading-5 text-[var(--color-text-muted)]">
                {t("voiceSettings.backlogWithRuntime")}
              </p>
            )}
          </fieldset>
        )}
        <div className="space-y-3 pt-1">
          <div className="min-w-0 text-xs leading-5 break-words">
            {form.error ? (
              <p role="alert" className="text-rose-600 dark:text-rose-300" data-status-tone="error">
                {form.error}
              </p>
            ) : form.notice ? (
              <p
                role="status"
                className="text-emerald-700 dark:text-emerald-300"
                data-status-tone="ok"
              >
                {form.notice}
              </p>
            ) : (
              <p className="text-[var(--color-text-muted)]">{t("voiceSettings.applyHint")}</p>
            )}
          </div>
          <SettingsSaveBar
            label={t("common:save")}
            busy={form.saving}
            onSave={() => void form.save()}
            disabled={form.saveDisabled || !form.runtimeChanged}
            actions={
              <>
                {hasRuntimeDraft && (
                  <Button
                    variant="secondary"
                    disabled={form.editingDisabled}
                    onClick={form.discard}
                  >
                    {t("voiceSettings.discardRuntime")}
                  </Button>
                )}
                <VoiceRuntimeProfileActions
                  form={form}
                  name="Voice Secretary"
                  onEditingChange={setProfileEditing}
                />
              </>
            }
          />
        </div>
      </div>
    </ModalFrame>
  );
}
