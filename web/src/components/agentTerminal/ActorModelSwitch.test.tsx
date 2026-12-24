// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import type { Actor } from "../../types";
import { ActorModelSwitch } from "./ActorModelSwitch";
import { canSwitchActorModel } from "../modals/runtimeModelCommand";

const { updateActor } = vi.hoisted(() => ({ updateActor: vi.fn() }));
vi.mock("../../services/api/actors", () => ({ updateActor }));
vi.mock("../../services/api/system", () => ({ fetchRuntimeModels: vi.fn() }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: { model?: string }) =>
      options?.model ? `${key}:${options.model}` : key,
  }),
}));

let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  updateActor.mockReset().mockResolvedValue({ ok: true, result: {} });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

const claude = (command: string[]) =>
  ({ id: "dev", runtime: "claude", runtime_mode: "default", command }) as unknown as Actor;

it("offers the switch only where the member's own command chooses the model", () => {
  expect(canSwitchActorModel(claude([]))).toBe(true);
  expect(canSwitchActorModel({ ...claude([]), profile_id: "p1" } as Actor)).toBe(false);
  expect(
    canSwitchActorModel({ id: "x", runtime: "codex", runtime_mode: "acp" } as unknown as Actor),
  ).toBe(false);
  expect(
    canSwitchActorModel({
      id: "x",
      runtime: "antigravity",
      runtime_mode: "acp",
    } as unknown as Actor),
  ).toBe(true);
  expect(canSwitchActorModel({ id: "x", runtime: "opencode" } as unknown as Actor)).toBe(false);
});

it("saves the chosen model to the command and restarts a running member", async () => {
  const onRestart = vi.fn();
  await act(async () =>
    root.render(
      <ActorModelSwitch
        actor={claude(["claude", "--model", "sonnet"])}
        groupId="g1"
        running
        onRestart={onRestart}
      />,
    ),
  );
  const trigger = host.querySelector<HTMLButtonElement>("button")!;
  expect(trigger.getAttribute("aria-label")).toBe("runtimeModelSwitch:sonnet");
  await act(async () => trigger.click());
  const save = () =>
    [...document.querySelectorAll<HTMLButtonElement>("button")].find(
      (button) => button.textContent === "runtimeModelSaveRestart",
    )!;
  // Nothing changed yet.
  expect(save().disabled).toBe(true);
  await act(async () =>
    document
      .querySelector<HTMLButtonElement>('button[role="combobox"][aria-label="runtimeModel"]')!
      .click(),
  );
  const opus = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find((item) =>
    item.textContent?.includes("Opus"),
  );
  await act(async () => opus!.click());
  await act(async () => save().click());
  expect(updateActor).toHaveBeenCalledWith("g1", "dev", undefined, "claude --model opus");
  expect(onRestart).toHaveBeenCalledTimes(1);
});
