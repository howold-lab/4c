// @vitest-environment happy-dom
import { act } from "react";
import { settle } from "@ui-sdk/core/testing";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import { VoiceProviderSelect } from "./VoiceProviderSelect";
import type { CodexVoiceSessionController } from "./useCodexVoiceSessionController";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) =>
      ({
        codexVoiceProviderLabel: "Voice source",
        "codexVoiceProviders.codex": "Codex Voice",
        "codexVoiceProviders.grok": "Grok Voice",
        codexVoiceProviderUnavailable: "Unavailable provider",
        "codexVoiceErrors.grok_voice_build_login_unsupported": "Grok login not usable",
      })[key] || key,
  }),
}));

let host: HTMLDivElement;
let root: Root;
let controller: CodexVoiceSessionController;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  controller = {
    preferences: { provider: "codex" },
    call: null,
    isEngaged: false,
    updatePreferences: vi.fn(),
    clearError: vi.fn(),
  } as unknown as CodexVoiceSessionController;
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

function render() {
  act(() => root.render(<VoiceProviderSelect controller={controller} />));
  return host.querySelector<HTMLButtonElement>('button[aria-label="Voice source"]')!;
}

it("opens both providers, focuses the selection and supports keyboard navigation", async () => {
  const trigger = render();
  expect(trigger.getAttribute("aria-haspopup")).toBe("listbox");
  act(() => trigger.click());
  const items = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]'));
  expect(items.map((item) => item.querySelector("span")?.textContent)).toEqual([
    "Codex Voice",
    "Grok Voice",
  ]);
  await act(settle);
  expect(document.activeElement).toBe(items[0]);
  act(() => items[0].dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true })));
  await act(settle);
  expect(document.activeElement).toBe(items[1]);
  act(() => items[1].click());
  expect(controller.updatePreferences).toHaveBeenCalledExactlyOnceWith({ provider: "grok" });
  expect(controller.clearError).toHaveBeenCalledOnce();
  await act(settle);
  expect(document.activeElement).toBe(trigger);
});
it("does not offer a provider the host cannot use, but keeps a saved choice of it visible with the reason", () => {
  controller.providers = [
    {
      id: "codex",
      voices: [],
      default_voice: "",
      credentials_available: true,
      native_runtime_available: true,
    },
    {
      id: "grok",
      voices: [],
      default_voice: "",
      credentials_available: false,
      native_runtime_available: true,
      unavailable_reason: "grok_voice_build_login_unsupported",
    },
  ];
  controller.preferences = { provider: "grok" } as CodexVoiceSessionController["preferences"];
  const trigger = render();
  expect(trigger.textContent).toContain("Unavailable provider");
  act(() => trigger.click());
  const items = Array.from(document.querySelectorAll<HTMLElement>('[role="option"]'));
  expect(items.map((item) => item.querySelector("span")?.textContent)).toEqual(["Codex Voice"]);
  expect(document.body.textContent).toContain("Grok login not usable");
  // Nothing changes the saved choice until the user picks another provider.
  expect(controller.updatePreferences).not.toHaveBeenCalled();
  act(() => items[0].click());
  expect(controller.updatePreferences).toHaveBeenCalledExactlyOnceWith({ provider: "codex" });
});
