import { useState } from "react";
import { useTranslation } from "react-i18next";
import { CodexVoiceAudioSettings } from "./CodexVoiceAudioSettings";
import { CodexVoicePreferenceFields } from "./CodexVoicePreferenceFields";
import { useVoicePreferences } from "./useVoicePreferences";
import { PillTabs } from "../../components/ui/pill-tabs";
import type { CodexVoiceSessionController } from "./useCodexVoiceSessionController";

type SettingsSection = "audio" | "notifications";
type Props = { active: boolean; controller: CodexVoiceSessionController };

/**
 * Realtime calls in Voice settings: the call's service and speaking voice, then what the voice
 * reads out. Both apply whoever the call talks to; Chet's own runtime lives in Chet's settings.
 */
export function CodexVoiceSettingsPanel({ active, controller }: Props) {
  const { t } = useTranslation("modals");
  const [section, setSection] = useState<SettingsSection>("audio");
  const preferences = useVoicePreferences(active);
  return (
    <section className="@container/voice-settings min-w-0" data-codex-voice-settings-panel="true">
      <PillTabs
        ariaLabel={t("codexVoiceSettings")}
        idBase="codex-voice-settings"
        value={section}
        onChange={setSection}
        items={[
          {
            id: "audio",
            label: t("codexVoiceSettingsVoiceAudio"),
            panelClassName: "space-y-5",
            content: (
              <>
                <CodexVoiceAudioSettings controller={controller} />
                <CodexVoicePreferenceFields preferences={preferences} section="audio" />
              </>
            ),
          },
          {
            id: "notifications",
            label: t("voicePreferences.notifications"),
            content: (
              <CodexVoicePreferenceFields preferences={preferences} section="notifications" />
            ),
          },
        ]}
      />
    </section>
  );
}
