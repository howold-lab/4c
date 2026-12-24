import { useEffect, useRef, useState, type RefObject } from "react";
import { ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from "@ui-sdk/react/collapsible";
import { useVoiceAudioStore } from "../../stores/useVoiceAudioStore";
import { SelectCombobox } from "../../components/SelectCombobox";
import { LcdIcon } from "../../components/Icons";
import { inputClass, secondaryButtonClass } from "../../components/modals/settings/types";
import { SettingsCard, SettingsRow } from "../../components/modals/settings/SettingsKit";
import { classNames } from "../../utils/classNames";
import type { useVoiceAudioDevices } from "./useVoiceAudioDevices";

export function VoiceAudioSettings({
  active,
  devices,
  focusRequest = 0,
  initialFocusRef,
  alwaysOpen = false,
}: {
  active: boolean;
  devices: ReturnType<typeof useVoiceAudioDevices>;
  focusRequest?: number;
  initialFocusRef?: RefObject<HTMLElement | null>;
  /** Shown as its own tab: always open, with nothing to fold. */
  alwaysOpen?: boolean;
}) {
  const { t } = useTranslation("settings");
  const { preferences, update, storageError } = useVoiceAudioStore();
  const [expandedState, setExpanded] = useState(focusRequest > 0);
  const expanded = alwaysOpen || expandedState;
  const error = storageError ? t("voiceAudio.storageUnavailable") : devices.error;
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!active || !focusRequest) return;
    setExpanded(true);
    const frame = requestAnimationFrame(() => {
      ref.current?.scrollIntoView({ block: "start" });
      ref.current
        ?.querySelector<HTMLButtonElement>('[role="combobox"]')
        ?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [active, focusRequest]);
  const inputSummary = preferences.inputDeviceId
    ? devices.label("input", preferences.inputDeviceId)
    : t("voiceAudio.systemDefault");
  const outputSummary = !devices.supportsOutputSelection
    ? t("voiceAudio.systemSpeaker")
    : preferences.outputDeviceId
      ? devices.label("output", preferences.outputDeviceId)
      : t("voiceAudio.systemDefault");
  return (
    <section
      ref={(node) => {
        ref.current = node;
        if (node && focusRequest && initialFocusRef)
          initialFocusRef.current = node.querySelector<HTMLElement>('[role="combobox"]');
      }}
      className="min-w-0"
      aria-labelledby="voice-audio-heading"
      data-voice-audio-settings
    >
      <Collapsible open={expanded} onOpenChange={setExpanded}>
        <SettingsCard
          title={<span id="voice-audio-heading">{t("voiceAudio.title")}</span>}
          description={
            expanded ? (
              t("voiceAudio.scope")
            ) : (
              <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-0.5">
                <span>{`${t("voiceAudio.microphone")}: ${inputSummary}`}</span>
                <span aria-hidden="true">·</span>
                <span>{`${t("voiceAudio.speaker")}: ${outputSummary}`}</span>
              </span>
            )
          }
          actions={
            alwaysOpen ? undefined : (
              <CollapsibleTrigger
                className={classNames(secondaryButtonClass(), "inline-flex items-center gap-1.5")}
              >
                <LcdIcon
                  icon={ChevronDown}
                  glyph="chevron-down"
                  size={14}
                  aria-hidden="true"
                  className={classNames("transition-transform", expanded && "rotate-180")}
                />
              </CollapsibleTrigger>
            )
          }
        >
          <CollapsiblePanel id="voice-audio-body" keepMounted className="p-0">
            <SettingsRow label={t("voiceAudio.microphone")}>
              <SelectCombobox
                ariaLabel={t("voiceAudio.microphone")}
                className={inputClass()}
                value={preferences.inputDeviceId}
                placeholder={t(
                  devices.loaded || devices.error
                    ? "voiceAudio.savedUnavailable"
                    : "voiceAudio.loading",
                )}
                onChange={(inputDeviceId) => update({ inputDeviceId })}
                items={[
                  { value: "", label: t("voiceAudio.systemDefault") },
                  ...devices.inputs.map((device) => ({
                    value: device.deviceId,
                    label: devices.label("input", device.deviceId),
                  })),
                ]}
              />
            </SettingsRow>
            <SettingsRow label={t("voiceAudio.speaker")}>
              {devices.supportsOutputSelection ? (
                <SelectCombobox
                  ariaLabel={t("voiceAudio.speaker")}
                  className={inputClass()}
                  value={preferences.outputDeviceId}
                  placeholder={t(
                    devices.loaded || devices.error
                      ? "voiceAudio.savedUnavailable"
                      : "voiceAudio.loading",
                  )}
                  onChange={(outputDeviceId) => update({ outputDeviceId })}
                  items={[
                    { value: "", label: t("voiceAudio.systemDefault") },
                    ...devices.outputs.map((device) => ({
                      value: device.deviceId,
                      label: devices.label("output", device.deviceId),
                    })),
                  ]}
                />
              ) : (
                <p className="text-xs leading-5 text-[var(--color-text-muted)]">
                  {t("voiceAudio.systemSpeaker")}
                </p>
              )}
            </SettingsRow>
            <div className="space-y-2 py-3.5">
              <p className="text-xs leading-5 text-[var(--color-text-muted)]">
                {t("voiceAudio.applyHint")} {t("voiceAudio.browserAsrHint")}
              </p>
              <p
                role={error ? "alert" : undefined}
                className={
                  error
                    ? "text-xs leading-5 text-rose-600 dark:text-rose-400"
                    : "text-xs leading-5 text-[var(--color-text-muted)]"
                }
              >
                {error || t("voiceAudio.permissionHint")}
              </p>
            </div>
          </CollapsiblePanel>
        </SettingsCard>
      </Collapsible>
    </section>
  );
}
