// @vitest-environment happy-dom
import { act } from "react";
import { createAgent } from "@ui-sdk/react/agent";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import type { GlobalVoiceSecretaryState } from "../../../services/api";
import { actorProfileIdentityKey } from "../../../utils/actorProfiles";
const mocks = vi.hoisted(() => ({
  fetch: vi.fn(),
  save: vi.fn(),
  preferences: vi.fn(),
  upsert: vi.fn(),
  copySecrets: vi.fn(),
  updateProfileEnv: vi.fn(),
  t: (key: string) => key,
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("../../../services/api", () => ({
  fetchGlobalVoiceSecretary: mocks.fetch,
  saveGlobalVoiceSecretary: mocks.save,
  saveGlobalVoiceSecretaryPreferences: mocks.preferences,
  upsertActorProfile: mocks.upsert,
  copyVoiceSecretaryPrivateEnvToProfile: mocks.copySecrets,
  updateProfilePrivateEnv: mocks.updateProfileEnv,
}));
vi.mock("../../../features/codexVoice/CodexVoiceSettingsPanel", () => ({
  CodexVoiceSettingsPanel: ({ active }: { active: boolean }) => (
    <div data-realtime-settings data-active={String(active)} />
  ),
}));
vi.mock("./LocalAsrModels", () => ({ LocalAsrModels: () => null }));
vi.mock("../ActorSecretManager", () => ({
  ActorSecretManager: ({
    changes,
    onChangesChange,
  }: {
    changes: unknown;
    onChangesChange: (value: unknown) => void;
  }) => (
    <button
      type="button"
      onClick={() =>
        onChangesChange({
          setVars: { SECRETARY_FIXTURE: "fixture-draft" },
          unsetKeys: [],
          clearAll: false,
        })
      }
      data-staged-secret={JSON.stringify(changes)}
    >
      stage-secret
    </button>
  ),
}));
vi.mock("../../../services/api/voiceAsrProviders", () => ({
  fetchVoiceAsrProviders: async () => ({
    ok: true,
    result: {
      providers: [
        {
          provider: "bailian",
          configured: false,
          region: "beijing",
          workspace_id: "",
          model: "fun-asr-realtime",
          resource_id: "",
          auth_mode: "api_key",
          has_api_key: false,
          has_app_id: false,
          has_access_token: false,
        },
      ],
    },
  }),
  saveVoiceAsrProvider: vi.fn(),
  probeVoiceAsrProvider: vi.fn(),
}));
vi.mock("../../SelectCombobox", () => ({
  SelectCombobox: ({
    value,
    items,
    onChange,
    disabled,
    ariaLabel,
  }: {
    value: string;
    items: { value: string; label: string }[];
    onChange: (value: string) => void;
    disabled: boolean;
    ariaLabel: string;
  }) => (
    <select
      aria-label={ariaLabel}
      value={value}
      disabled={disabled}
      onChange={(event) => onChange(event.target.value)}
    >
      {items.map((item) => (
        <option key={item.value} value={item.value}>
          {item.label}
        </option>
      ))}
    </select>
  ),
}));
import { SecretaryRuntimeEditor } from "./SecretaryRuntimeEditor";
import { VoiceSettingsTab } from "./VoiceSettingsTab";
import { defaultSecretaryPreferences } from "./useVoiceSecretarySettings";
const state: GlobalVoiceSecretaryState = {
  settings: { profile_id: "", config: defaultSecretaryPreferences },
  environment_keys: [],
  configured: false,
  ready: false,
  readiness_code: "not_configured",
  readiness_error: "Global Voice Secretary is not configured",
  profiles: [
    {
      id: "p",
      name: "Codex",
      runtime: "codex",
      scope: "global",
      owner_id: "",
    } as GlobalVoiceSecretaryState["profiles"][number],
  ],
};
const voice = {
  analystSettings: { saving: false, profileSaving: false },
  controller: {},
  setAnalystSettingsActive: () => undefined,
} as unknown as import("../../../features/codexVoice/useCodexVoiceShell").CodexVoiceShellState;
describe("global voice configuration", () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;
  let guard: () => boolean;
  const register = (value: () => boolean) => {
    guard = value;
  };
  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
    mocks.fetch.mockReset().mockResolvedValue({ ok: true, result: state });
    mocks.save.mockReset();
    mocks.upsert.mockReset();
    mocks.copySecrets.mockReset();
    mocks.updateProfileEnv.mockReset();
    vi.stubGlobal(
      "prompt",
      vi.fn(() => "Secretary reusable"),
    );
    mocks.preferences
      .mockReset()
      .mockImplementation(async (patch) => ({
        ok: true,
        result: {
          ...state,
          settings: { ...state.settings, config: { ...state.settings.config, ...patch } },
        },
      }));
    guard = () => true;
    vi.stubGlobal(
      "confirm",
      vi.fn(() => false),
    );
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const render = (section: "secretary" | "realtime" | "audio" = "secretary") =>
    act(async () =>
      root.render(
        <VoiceSettingsTab
          voice={voice}
          section={section}
          onSectionChange={() => undefined}
          isDark={false}
          isActive
          onBeforeLeaveChange={register}
        />,
      ),
    );
  const closeEditor = vi.fn();
  const renderEditor = () =>
    act(async () => root.render(<SecretaryRuntimeEditor isDark={false} onClose={closeEditor} />));
  const button = (text: string) =>
    Array.from(host.querySelectorAll<HTMLButtonElement>("button")).find(
      (item) => item.textContent === text,
    )!;
  const select = (label: string) =>
    host.querySelector<HTMLSelectElement>(`select[aria-label="${label}"]`)!;
  const change = async (label: string, value: string) =>
    act(async () => {
      const input = select(label);
      input.value = value;
      input.dispatchEvent(new Event("change", { bubbles: true }));
    });
  it("keeps only capture and processing in voice preferences", async () => {
    await render();
    const tabs = host.querySelectorAll('[role="tablist"]');
    expect([...tabs[0].querySelectorAll('[role="tab"]')].map((tab) => tab.textContent)).toEqual([
      "voiceSettings.realtime",
      "voiceSettings.secretary",
      "voiceAudio.title",
    ]);
    expect([...tabs[1].querySelectorAll('[role="tab"]')].map((tab) => tab.textContent)).toEqual([
      "voiceSettings.captureTitle",
      "voiceSettings.processingTitle",
    ]);
    expect(select("runtime")).toBeNull();
    const controls = createAgent()
      .snapshot()
      .filter((item) => !item.offPage && item.component === "tabs");
    expect(controls.map((item) => item.label)).toContain("voiceSettings.secretary");
  });
  it("keeps unsaved runtime edits until discard is confirmed", async () => {
    closeEditor.mockClear();
    await renderEditor();
    expect(select("runtime").value).toBe("");
    await change("runtime", "claude");
    const close = host.querySelector<HTMLButtonElement>("[data-modal-close]")!;
    await act(async () => close.click());
    expect(closeEditor).not.toHaveBeenCalled();
    expect(select("runtime").value).toBe("claude");
    vi.mocked(window.confirm).mockReturnValueOnce(true);
    await act(async () => close.click());
    expect(closeEditor).toHaveBeenCalledOnce();
  });
  it.each([
    ["pi", "default", "Pi (RPC)"],
    ["kimi", "acp", "Kimi Code (ACP)"],
    ["auggie", "acp", "Auggie (Augment) (ACP)"],
    ["kiro", "acp", "Kiro CLI (ACP)"],
    ["hermes", "acp", "Hermes Agent (ACP)"],
    ["droid", "acp", "Droid (ACP)"],
  ] as const)(
    "selects and saves the supported %s Secretary surface",
    async (runtime, runtimeMode, label) => {
      await renderEditor();
      const option = [...select("runtime").options].find((item) => item.value === runtime);
      expect(option?.textContent).toBe(label);
      await change("runtime", runtime);
      mocks.save.mockResolvedValueOnce({
        ok: true,
        result: {
          ...state,
          configured: true,
          settings: { ...state.settings, runtime, runtime_mode: runtimeMode },
        },
      });
      await act(async () => button("common:save").click());
      expect(mocks.save).toHaveBeenCalledWith(
        expect.objectContaining({ runtime, runtime_mode: runtimeMode }),
        { environment: { set: {}, unset: [], clear: false } },
      );
    },
  );
  it("shows the audio devices as their own tab, open with nothing to fold", async () => {
    await render("audio");
    const panel = host.querySelector<HTMLElement>("#voice-settings-audio-panel")!;
    expect(panel.hidden).toBe(false);
    expect(panel.querySelector("[data-voice-audio-settings]")).not.toBeNull();
    expect(panel.querySelector('[aria-controls="voice-audio-body"]')).toBeNull();
    expect(host.querySelector<HTMLElement>("#voice-settings-secretary-panel")!.hidden).toBe(true);
    await render("realtime");
    expect(host.querySelector<HTMLElement>("#voice-settings-audio-panel")!.hidden).toBe(true);
  });
  it("shows Realtime calls with no Chet runtime in it", async () => {
    await render("realtime");
    expect(host.querySelector("[data-realtime-settings]")?.getAttribute("data-active")).toBe(
      "true",
    );
    // Chet's runtime has its own settings page; leaving Voice never waits on it.
    expect(guard()).toBe(true);
  });
  it.each([
    ["owner_unavailable", "ownerUnavailable"],
    ["invalid_configuration", "invalidConfiguration"],
  ] as const)("shows %s separately from saved configuration", async (code, title) => {
    mocks.fetch.mockResolvedValueOnce({
      ok: true,
      result: {
        ...state,
        settings: { ...state.settings, runtime: "codex" },
        configured: true,
        ready: false,
        readiness_code: code,
        readiness_error: "Safe fixture diagnostic",
      },
    });
    await renderEditor();
    expect(host.textContent).toContain(`voiceSettings.readiness.${title}`);
    expect(host.textContent).toContain("Safe fixture diagnostic");
    expect(host.textContent).not.toContain("Global Voice Secretary is not configured");
  });
  it("preserves a Profile draft across refresh and saves its scoped identity", async () => {
    let resolve!: (value: unknown) => void;
    mocks.fetch.mockImplementationOnce(
      () =>
        new Promise((done) => {
          resolve = done;
        }),
    );
    await renderEditor();
    expect(button("common:save").disabled).toBe(true);
    await act(async () => resolve({ ok: true, result: state }));
    mocks.save.mockResolvedValueOnce({
      ok: true,
      result: { ...state, configured: true, settings: { ...state.settings, profile_id: "p" } },
    });
    await act(async () => button("fromActorProfile").click());
    expect(mocks.save).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ profile_id: "p", profile_scope: "global" }),
      {},
    );
    expect(select("actorProfile").value).toBe(actorProfileIdentityKey(state.profiles[0]));
    expect(button("common:save").disabled).toBe(true);
    await act(async () => button("voiceSettings.refresh").click());
    expect(mocks.fetch).toHaveBeenCalledTimes(2);
    expect(mocks.save).toHaveBeenCalledTimes(1);
  });
  it("preserves staged secrets and runtime on failure, then clears only after success", async () => {
    await renderEditor();
    mocks.save.mockResolvedValueOnce({
      ok: false,
      error: { code: "fixture_failure", message: "runtime not saved" },
    });
    await change("runtime", "copilot");
    expect(mocks.save).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ runtime: "copilot" }),
      expect.anything(),
    );
    expect(select("runtime").value).toBe("copilot");
    expect(mocks.save.mock.calls[0][0]).not.toHaveProperty("config");
    await act(async () => button("stage-secret").click());
    expect(mocks.save).toHaveBeenCalledTimes(1);
    mocks.save.mockResolvedValueOnce({
      ok: false,
      error: { code: "fixture_failure", message: "save failed" },
    });
    await act(async () => button("common:save").click());
    expect(button("common:save").disabled).toBe(false);
    expect(button("stage-secret").dataset.stagedSecret).toContain("fixture-draft");
    mocks.save.mockResolvedValueOnce({
      ok: true,
      result: {
        ...state,
        configured: true,
        environment_keys: ["SECRETARY_FIXTURE"],
        settings: { ...state.settings, runtime: "copilot", runtime_mode: "acp" },
      },
    });
    await act(async () => button("common:save").click());
    expect(mocks.save).toHaveBeenLastCalledWith(
      expect.objectContaining({ runtime: "copilot", runtime_mode: "acp" }),
      expect.objectContaining({
        environment: { set: { SECRETARY_FIXTURE: "fixture-draft" }, unset: [], clear: false },
      }),
    );
    expect(button("common:save").disabled).toBe(true);
    expect(button("stage-secret").dataset.stagedSecret).not.toContain("fixture-draft");
  });
  it("keeps an earlier failed preference visible after a different preference succeeds", async () => {
    await render();
    mocks.preferences.mockResolvedValueOnce({
      ok: false,
      error: { code: "fixture", message: "language not saved" },
    });
    await change("voiceSettings.defaultLanguage", "ja-JP");
    await change("assistants.recognitionBackend", "external_provider_asr");
    expect(select("voiceSettings.defaultLanguage").value).toBe("ja-JP");
    expect(host.querySelector('#voice-settings-secretary-panel [role="alert"]')?.textContent).toBe(
      "language not saved",
    );
    await act(async () => button("voiceSettings.retryPreferences").click());
    expect(mocks.preferences).toHaveBeenLastCalledWith({ recognition_language: "ja-JP" });
  });
  it("keeps unsaved work rules across voice tabs without writing runtime settings", async () => {
    await render();
    const rules = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="voiceSettings.workRules"]',
    )!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(
        rules,
        "unsaved-rules",
      );
      rules.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await render("realtime");
    await render();
    expect(mocks.save).not.toHaveBeenCalled();
    expect(rules.value).toBe("unsaved-rules");
    expect(button("voiceSettings.saveRules").disabled).toBe(false);
    expect(guard()).toBe(false);
    await act(async () => button("voiceSettings.saveRules").click());
    expect(mocks.preferences).toHaveBeenLastCalledWith({ guidance: "unsaved-rules" });
    expect(guard()).toBe(true);
  });
  it("copies only Secretary secrets to a new Profile and retains drafts across partial failure", async () => {
    await renderEditor();
    mocks.save.mockResolvedValueOnce({
      ok: true,
      result: {
        ...state,
        settings: { ...state.settings, runtime: "copilot", runtime_mode: "acp" },
      },
    });
    await change("runtime", "copilot");
    expect(mocks.save).toHaveBeenCalledTimes(1);
    mocks.save.mockClear();
    await act(async () => button("stage-secret").click());
    const profile = {
      id: "new-profile",
      name: "Secretary reusable",
      runtime: "copilot",
      runtime_mode: "acp",
      command: [],
      revision: 1,
      scope: "global",
      owner_id: "",
    };
    mocks.upsert.mockResolvedValue({ ok: true, result: { profile } });
    mocks.copySecrets.mockResolvedValue({ ok: true, result: { keys: [] } });
    mocks.updateProfileEnv.mockResolvedValueOnce({
      ok: false,
      error: { message: "fixture secret write failed" },
    });
    await act(async () => button("addToActorProfiles").click());
    expect(button("stage-secret").dataset.stagedSecret).toContain("fixture-draft");
    expect(select("runtime").value).toBe("copilot");
    expect(mocks.save).not.toHaveBeenCalled();
    mocks.updateProfileEnv.mockResolvedValueOnce({
      ok: true,
      result: { keys: ["SECRETARY_FIXTURE"] },
    });
    await act(async () => button("addToActorProfiles").click());
    expect(mocks.copySecrets).toHaveBeenCalledExactlyOnceWith("new-profile");
    expect(mocks.upsert).toHaveBeenLastCalledWith(
      expect.objectContaining({ id: "new-profile", runtime: "copilot", runtime_mode: "acp" }),
      1,
    );
    expect(mocks.updateProfileEnv).toHaveBeenLastCalledWith(
      "new-profile",
      { SECRETARY_FIXTURE: "fixture-draft" },
      [],
      false,
      { scope: "global", ownerId: "" },
    );
    expect(select("actorProfile").value).toContain("new-profile");
    expect(mocks.save).not.toHaveBeenCalled();
    await act(async () => host.querySelector<HTMLButtonElement>("[data-modal-close]")!.click());
    expect(window.confirm).toHaveBeenCalledWith("voiceSettings.discardChanges");
  });
  it("saves a valid interval on blur rather than each digit or an invalid input", async () => {
    await render();
    const input = host.querySelector<HTMLInputElement>(
      'input[aria-label="assistants.documentUpdateInterval"]',
    )!;
    const fill = (value: string) =>
      act(async () => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(
          input,
          value,
        );
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
    await fill("3");
    await act(async () => input.dispatchEvent(new FocusEvent("focusout", { bubbles: true })));
    expect(mocks.preferences).not.toHaveBeenCalled();
    await fill("45");
    expect(mocks.preferences).not.toHaveBeenCalled();
    await act(async () => input.dispatchEvent(new FocusEvent("focusout", { bubbles: true })));
    expect(mocks.preferences).toHaveBeenCalledExactlyOnceWith({
      auto_document_max_window_seconds: 45,
    });
  });
  it("retains unsaved ASR credentials when another section is shown", async () => {
    await render();
    await change("assistants.recognitionBackend", "external_provider_asr");
    const input = host.querySelector<HTMLInputElement>('input[type="password"]')!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(
        input,
        "fixture-private-draft",
      );
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await render("realtime");
    expect(guard()).toBe(false);
    expect(input.value).toBe("fixture-private-draft");
  });
  it("requires an explicit backlog decision on first runtime configuration", async () => {
    mocks.fetch.mockResolvedValueOnce({ ok: true, result: { ...state, backlog_sources: 3 } });
    await renderEditor();
    await change("runtime", "codex");
    expect(button("common:save").disabled).toBe(true);
    expect(mocks.save).not.toHaveBeenCalled();
    mocks.save.mockResolvedValueOnce({
      ok: true,
      result: {
        ...state,
        settings: { ...state.settings, runtime: "codex" },
        configured: true,
        backlog_sources: 3,
        held_sources: 3,
      },
    });
    await act(async () =>
      host.querySelectorAll<HTMLInputElement>('input[name="secretary-backlog"]')[1].click(),
    );
    expect(mocks.save).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ runtime: "codex" }),
      expect.objectContaining({ backlog_action: "hold" }),
    );
  });
});
