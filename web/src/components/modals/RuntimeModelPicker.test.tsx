// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import { RuntimeModelPicker } from "./RuntimeModelPicker";
import type { ModelRuntime } from "./runtimeModelCommand";

const { fetchRuntimeModels } = vi.hoisted(() => ({ fetchRuntimeModels: vi.fn() }));
vi.mock("../../services/api/system", () => ({ fetchRuntimeModels }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: { name?: string }) =>
      options?.name ? `${key}:${options.name}` : key,
  }),
}));

const codexModels = [
  {
    id: "gpt-6.3-astra",
    label: "GPT-6.3-Astra",
    is_default: true,
    default_effort: "medium",
    efforts: [{ value: "low" }, { value: "medium" }, { value: "persistent" }],
  },
  {
    id: "gpt-6-luna",
    label: "GPT-6-Luna",
    is_default: false,
    default_effort: "medium",
    efforts: [{ value: "low" }, { value: "medium" }],
  },
];
let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  fetchRuntimeModels
    .mockReset()
    .mockResolvedValue({
      ok: true,
      result: { complete: true, fetched_at: "", models: codexModels },
    });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

async function render(runtime: ModelRuntime, command: string, onCommandChange = vi.fn()) {
  await act(async () =>
    root.render(
      <RuntimeModelPicker runtime={runtime} command={command} onCommandChange={onCommandChange} />,
    ),
  );
  return onCommandChange;
}

async function openModels() {
  await act(async () =>
    host
      .querySelector<HTMLButtonElement>('button[role="combobox"][aria-label="runtimeModel"]')!
      .click(),
  );
}

async function choose(label: string) {
  const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((item) =>
    item.textContent?.includes(label),
  );
  await act(async () => option!.click());
}

it("lists Codex models only when a menu opens, then names the defaults", async () => {
  await render("codex", "codex --search");
  expect(fetchRuntimeModels).not.toHaveBeenCalled();
  await openModels();
  expect(fetchRuntimeModels).toHaveBeenCalledWith("codex", { refresh: false });
  const text = host.textContent || "";
  expect(text).toContain("runtimeModelDefaultNamed:GPT-6.3-Astra");
  expect(text).toContain("runtimeEffortDefaultNamed:medium");
  expect(text).toContain("runtimeModelsHint");
});

it("shows the model already in the command, even one the CLI does not list", async () => {
  await render("codex", "codex --search -m gpt-6-luna -c model_reasoning_effort=low");
  await openModels();
  expect(host.textContent).toContain("GPT-6-Luna");
  await render("codex", "codex --search -m my-private-model");
  expect(host.textContent).toContain("my-private-model");
});

it("refreshes past the cache and explains a missing CLI", async () => {
  fetchRuntimeModels.mockResolvedValueOnce({
    ok: false,
    error: { code: "runtime_not_installed", message: "" },
  });
  await render("codex", "codex --search");
  await openModels();
  expect(host.textContent).toContain("runtimeModelsNotInstalled");
  const refresh = [...host.querySelectorAll("button")].find(
    (button) => button.textContent === "runtimeModelsRefresh",
  );
  await act(async () => refresh!.click());
  expect(fetchRuntimeModels).toHaveBeenLastCalledWith("codex", { refresh: true });
  expect(host.textContent).toContain("runtimeModelsHint");
});

it("offers Claude's aliases and efforts without starting a CLI", async () => {
  const onChange = await render("claude", "");
  expect(host.textContent).toContain("runtimeModelsAliasHint");
  expect(host.querySelector('[aria-label="runtimeEffort"]')).not.toBeNull();
  await openModels();
  expect(fetchRuntimeModels).not.toHaveBeenCalled();
  await choose("Opus");
  // An empty command is the default Claude command, so the choice is added to it.
  expect(onChange).toHaveBeenCalledWith("claude --dangerously-skip-permissions --model opus");
});

it("lists Antigravity models and writes only --model", async () => {
  fetchRuntimeModels.mockResolvedValue({
    ok: true,
    result: {
      complete: true,
      fetched_at: "",
      models: [
        { id: "gemini-4-neon-high", label: "Gemini 4 Neon (High)", is_default: false, efforts: [] },
      ],
    },
  });
  const onChange = await render("antigravity", "agy --dangerously-skip-permissions");
  expect(host.querySelector('[aria-label="runtimeEffort"]')).toBeNull();
  await openModels();
  expect(fetchRuntimeModels).toHaveBeenCalledWith("antigravity", { refresh: false });
  await choose("Gemini 4 Neon (High)");
  expect(onChange).toHaveBeenCalledWith(
    "agy --dangerously-skip-permissions --model gemini-4-neon-high",
  );
});
