import { useCallback, useEffect, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { SettingsPage } from "./SettingsKit";
import { VoiceAudioSettings } from "../../../features/voice/VoiceAudioSettings";
import { useVoiceAudioDevices } from "../../../features/voice/useVoiceAudioDevices";
import { CodexVoiceSettingsPanel } from "../../../features/codexVoice/CodexVoiceSettingsPanel";
import type { CodexVoiceShellState } from "../../../features/codexVoice/useCodexVoiceShell";
import { VoiceSecretarySettings } from "./VoiceSecretarySettings";
import { useVoiceSecretarySettings } from "./useVoiceSecretarySettings";
import { Button } from "../../ui/button";
import { UnderlineTabs } from "../../ui/underline-tabs";

/** Realtime calls, the Secretary, and the audio devices both of them use. */
export type VoiceSettingsSection = "realtime" | "secretary" | "audio";

export function VoiceSettingsTab({
  isActive,
  onBeforeLeaveChange,
  voice,
  section = "secretary",
  onSectionChange,
  audioRequest = 0,
  featureRequest = 0,
  initialFocusRef,
}: {
  voice: CodexVoiceShellState;
  section?: VoiceSettingsSection;
  onSectionChange: (section: VoiceSettingsSection) => void;
  isDark: boolean;
  audioRequest?: number;
  featureRequest?: number;
  initialFocusRef?: RefObject<HTMLElement | null>;
  isActive: boolean;
  onBeforeLeaveChange: (guard: () => boolean) => void;
}) {
  const { t } = useTranslation("settings");
  const form = useVoiceSecretarySettings(isActive);
  const devices = useVoiceAudioDevices(isActive);
  const featureTabs = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!isActive || !featureRequest || audioRequest) return;
    featureTabs.current?.scrollIntoView({ block: "start" });
    const selected =
      featureTabs.current?.querySelector<HTMLButtonElement>('[aria-selected="true"]');
    if (selected && initialFocusRef) initialFocusRef.current = selected;
    selected?.focus({ preventScroll: true });
  }, [isActive, featureRequest, audioRequest, section, initialFocusRef]);
  const [asrEditing, setAsrEditing] = useState({ dirty: false, busy: false });
  const [modelsBusy, setModelsBusy] = useState(false);
  const [leaveError, setLeaveError] = useState("");
  const updateAsrEditing = useCallback(
    (dirty: boolean, busy: boolean) => setAsrEditing({ dirty, busy }),
    [],
  );
  const beforeLeave = useCallback(() => {
    if (form.preferencesSaving || asrEditing.busy || modelsBusy) {
      setLeaveError(t("voiceSettings.waitForSave"));
      return false;
    }
    return (
      !(form.hasChanges || asrEditing.dirty) || window.confirm(t("voiceSettings.discardChanges"))
    );
  }, [form.preferencesSaving, form.hasChanges, asrEditing, modelsBusy, t]);
  useEffect(() => {
    onBeforeLeaveChange(beforeLeave);
    return () => onBeforeLeaveChange(() => true);
  }, [onBeforeLeaveChange, beforeLeave]);
  return (
    <div data-voice-settings>
      <SettingsPage
        title={t("voiceSettings.title")}
        description={t("voiceSettings.scopeHint")}
        actions={
          <Button
            variant="secondary"
            size="sm"
            onClick={() => {
              void devices.refresh();
              if (section === "secretary" && !form.editingDisabled) void form.load();
            }}
          >
            {t("voiceSettings.refresh")}
          </Button>
        }
      >
        <div ref={featureTabs}>
          <UnderlineTabs
            ariaLabel={t("voiceSettings.title")}
            idBase="voice-settings"
            tabs={(["realtime", "secretary", "audio"] as const).map((part) => ({
              id: part,
              label: part === "audio" ? t("voiceAudio.title") : t(`voiceSettings.${part}`),
              panelId: `voice-settings-${part}-panel`,
            }))}
            activeId={section}
            onChange={(id) => onSectionChange(id as VoiceSettingsSection)}
          />
        </div>
        <VoiceSecretarySettings
          active={isActive && section === "secretary"}
          visible={section === "secretary"}
          form={form}
          leaveError={leaveError}
          onAsrEditingChange={updateAsrEditing}
          onModelsBusyChange={setModelsBusy}
        />
        <section
          id="voice-settings-realtime-panel"
          role="tabpanel"
          hidden={section !== "realtime"}
          aria-labelledby="voice-settings-tab-realtime"
        >
          <CodexVoiceSettingsPanel
            active={isActive && section === "realtime"}
            controller={voice.controller}
          />
        </section>
        <section
          id="voice-settings-audio-panel"
          role="tabpanel"
          hidden={section !== "audio"}
          aria-labelledby="voice-settings-tab-audio"
        >
          <VoiceAudioSettings
            active={isActive && section === "audio"}
            devices={devices}
            focusRequest={audioRequest}
            initialFocusRef={initialFocusRef}
            alwaysOpen
          />
        </section>
      </SettingsPage>
    </div>
  );
}
