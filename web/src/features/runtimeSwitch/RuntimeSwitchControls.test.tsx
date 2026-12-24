// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import type { Actor, ActorProfile, DeviceSessionSource, LocalSessionSource } from "../../types";
import { actorProfileIdentityKey } from "../../utils/actorProfiles";

const mocks = vi.hoisted(() => ({
  fetchLocalSessions: vi.fn(),
  fetchDeviceSessionSources: vi.fn(),
  fetchActors: vi.fn(),
  switchActorRuntime: vi.fn(),
  fetchActorPrivateEnvKeys: vi.fn(),
  selectRuntime: vi.fn(),
  selectRuntimeMode: vi.fn(),
  refresh: vi.fn(),
}));
vi.mock("react-i18next", async (original) => ({
  ...(await original<typeof import("react-i18next")>()),
  useTranslation: () => ({
    t: (key: string, options?: { name?: string; from?: string; to?: string; keys?: string }) =>
      options?.keys
        ? `${key}:${options.keys}`
        : options?.from && options.to
          ? `${options.from} → ${options.to}`
          : options?.name
            ? `${key}:${options.name}`
            : key,
  }),
}));
vi.mock("../../services/api/localSessions", () => ({
  fetchLocalSessions: mocks.fetchLocalSessions,
}));
vi.mock("../../services/api/sessionNodes", () => ({
  fetchDeviceSessionSources: mocks.fetchDeviceSessionSources,
}));
vi.mock("../../services/api", () => ({
  fetchActors: mocks.fetchActors,
  switchActorRuntime: mocks.switchActorRuntime,
  fetchActorPrivateEnvKeys: mocks.fetchActorPrivateEnvKeys,
}));
vi.mock("./runtimeSwitchState", () => ({ refreshRuntimeSwitchGroup: mocks.refresh }));
vi.mock("../../components/SelectCombobox", () => ({
  SelectCombobox: ({
    value,
    onChange,
    items,
    ariaLabel,
  }: {
    value: string;
    onChange: (value: string) => void;
    ariaLabel: string;
    items: Array<{ value: string; label: string; description?: string; disabled?: boolean }>;
  }) => (
    <select aria-label={ariaLabel} value={value} onChange={(event) => onChange(event.target.value)}>
      <option value="" />
      {items.map((item) => (
        <option
          key={item.value}
          value={item.value}
          title={item.description}
          disabled={item.disabled}
        >
          {item.label}
        </option>
      ))}
    </select>
  ),
}));
vi.mock("../../components/modals/RuntimeSelector", () => ({
  RuntimeSelector: ({ onChange }: { onChange: (value: string) => void }) => {
    mocks.selectRuntime(onChange);
    return null;
  },
}));
vi.mock("../../components/modals/AcpRuntimeMode", () => ({
  AcpRuntimeMode: ({ onChange }: { onChange: (value: string) => void }) => {
    mocks.selectRuntimeMode(onChange);
    return null;
  },
}));

import { RuntimeSwitchControls } from "./RuntimeSwitchControls";
import { useGroupStore } from "../../stores";

const actor: Actor = {
  id: "old",
  generation: "generation-1",
  updated_at: "2026-01-01T00:00:00Z",
  external_session_id: "codex:old",
  runtime: "codex",
  title: "Old member",
};
const source = (source_id: string, title: string): LocalSessionSource => ({
  source_id,
  title,
  runtime: "codex",
  native_session_id: `${source_id}-session`,
  cwd: "/fixture",
  connected: true,
});
const device: DeviceSessionSource = {
  source_id: "remote:laptop:grant:source",
  source_kind: "device",
  source_revision: "confirmed-revision",
  node_id: "laptop",
  node_name: "Laptop",
  runtime: "claude",
  title: "Device conversation",
  cwd: "/only/on/laptop",
  connected: true,
};
let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  mocks.fetchLocalSessions.mockResolvedValue({
    ok: true,
    result: {
      sources: [
        source("codex:old", "old"),
        source("codex:new", "new"),
        source("codex:used", "used"),
      ],
    },
  });
  mocks.fetchActors.mockResolvedValue({
    ok: true,
    result: {
      actors: [actor, { id: "other", title: "Second", external_session_id: "codex:used" }],
    },
  });
  mocks.fetchDeviceSessionSources.mockResolvedValue({ ok: true, result: { sources: [] } });
  mocks.refresh.mockResolvedValue(undefined);
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.clearAllMocks();
  useGroupStore.setState({ runtimeDetectionStatus: "idle" });
});
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find(
    (item) => item.textContent === label,
  )!;
async function render(
  dirty = false,
  onCurrentSourceDirectory?: (directory: string) => void,
  shownActor = actor,
) {
  await act(async () => {
    root.render(
      <RuntimeSwitchControls
        groupId="g"
        actor={shownActor}
        targetKind="native"
        dirty={dirty}
        disabled={false}
        runtimes={[]}
        profiles={[]}
        profilesBusy={false}
        onCurrentSourceDirectory={onCurrentSourceDirectory}
      />,
    );
  });
}
async function chooseNew(sourceId = "codex:new") {
  const select = host.querySelector<HTMLSelectElement>(
    'select[aria-label="runtimeSwitch.source"]',
  )!;
  await act(async () => {
    select.value = sourceId;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
}

it("disables an occupied source and switches the selected session with confirmed identities", async () => {
  const onCurrentSourceDirectory = vi.fn();
  mocks.switchActorRuntime.mockResolvedValue({
    ok: true,
    result: {
      completion: "done",
      start: "native",
      from: { runtime: "codex" },
      to: { runtime: "codex" },
    },
  });
  await render(false, onCurrentSourceDirectory);
  expect(onCurrentSourceDirectory).toHaveBeenCalledWith("/fixture");
  expect(host.querySelector<HTMLOptionElement>('option[value="codex:used"]')?.disabled).toBe(true);
  expect(host.querySelector<HTMLOptionElement>('option[value="codex:used"]')?.title).toContain(
    "runtimeSwitch.sourceInUse:Second (other)",
  );
  await chooseNew();
  await act(async () => button("runtimeSwitch.switch").click());
  expect(mocks.switchActorRuntime).toHaveBeenCalledWith("g", "old", {
    expected_actor_generation: "generation-1",
    expected_actor_updated_at: "2026-01-01T00:00:00Z",
    expected_source_id: "codex:old",
    target: {
      kind: "native",
      source_id: "codex:new",
      expected_native_session_id: "codex:new-session",
    },
  });
  expect(mocks.refresh).toHaveBeenCalledWith("g");
});

it("keeps local targets usable when the device directory fails", async () => {
  mocks.fetchDeviceSessionSources.mockRejectedValueOnce(new Error("Device directory unavailable"));
  await render();
  await chooseNew();
  expect(host.textContent).toContain("runtimeSwitch.sourceLoadFailed");
  expect(button("runtimeSwitch.switch").disabled).toBe(false);
});

it.each([
  { code: "local_session_source_changed", message: "changed" },
  {
    code: "actor_switch_incomplete",
    message: "changed at commit",
    details: { cause: "local_session_source_changed", old_owner: "native" },
  },
])("submits the selected device and resets a stale selection ($code)", async (error) => {
  mocks.fetchDeviceSessionSources.mockResolvedValue({ ok: true, result: { sources: [device] } });
  mocks.switchActorRuntime.mockResolvedValue({ ok: false, error });
  const currentDirectory = vi.fn();
  await render(false, currentDirectory);
  expect(currentDirectory).toHaveBeenCalledWith("/fixture");
  await chooseNew(device.source_id);
  await act(async () => button("runtimeSwitch.switch").click());

  expect(mocks.switchActorRuntime).toHaveBeenCalledWith("g", "old", {
    expected_actor_generation: "generation-1",
    expected_actor_updated_at: "2026-01-01T00:00:00Z",
    expected_source_id: "codex:old",
    target: {
      kind: "device",
      source_id: device.source_id,
      expected_source_revision: "confirmed-revision",
    },
  });
  expect(host.textContent).toContain("runtimeSwitch.reselectDeviceSource");
  expect(button("runtimeSwitch.switch").disabled).toBe(true);
  mocks.fetchDeviceSessionSources.mockResolvedValue({
    ok: true,
    result: { sources: [{ ...device, source_revision: "newer", title: "Different conversation" }] },
  });
  await act(async () => button("runtimeSwitch.refreshSources").click());
  expect(button("runtimeSwitch.switch").disabled).toBe(true);
  await chooseNew(device.source_id);
  expect(button("runtimeSwitch.switch").disabled).toBe(false);
});

it("does not switch when existing edits are unsaved", async () => {
  await render(true);
  await chooseNew();
  await act(async () => button("runtimeSwitch.switch").click());
  expect(host.textContent).toContain("runtimeSwitch.dirty");
  expect(mocks.switchActorRuntime).not.toHaveBeenCalled();
});

it("blocks another attempt when the outcome is unknown", async () => {
  mocks.switchActorRuntime.mockResolvedValue({
    ok: false,
    error: { code: "actor_switch_unknown", message: "lost" },
  });
  const unknown = vi.fn();
  await act(async () => {
    root.render(
      <RuntimeSwitchControls
        groupId="g"
        actor={actor}
        targetKind="native"
        dirty={false}
        disabled={false}
        runtimes={[]}
        profiles={[]}
        profilesBusy={false}
        onOutcomeUnknown={unknown}
      />,
    );
  });
  await chooseNew();
  await act(async () => button("runtimeSwitch.switch").click());
  expect(unknown).toHaveBeenCalledOnce();
  expect(button("runtimeSwitch.switch").disabled).toBe(true);
  expect(host.textContent).toContain("runtimeSwitch.unknown");
});

it.each(["qoder", "vibe"])(
  "keeps %s on the mode-specific default command after switching",
  async (runtime) => {
    useGroupStore.setState({ runtimeDetectionStatus: "ready" });
    mocks.switchActorRuntime.mockResolvedValue({
      ok: true,
      result: { completion: "done", start: "stopped", from: { runtime: "codex" }, to: { runtime } },
    });
    await act(async () => {
      root.render(
        <RuntimeSwitchControls
          groupId="g"
          actor={actor}
          targetKind="managed"
          dirty={false}
          disabled={false}
          runtimes={[
            {
              name: runtime,
              display_name: runtime,
              available: true,
              mode_availability: { default: true, acp: true },
            },
          ]}
          profiles={[]}
          profilesBusy={false}
        />,
      );
    });
    await act(async () => mocks.selectRuntime.mock.lastCall![0](runtime));
    await act(async () => mocks.selectRuntimeMode.mock.lastCall![0]("default"));
    await act(async () => button("runtimeSwitch.switch").click());
    expect(mocks.switchActorRuntime).toHaveBeenCalledWith(
      "g",
      "old",
      expect.objectContaining({
        target: expect.objectContaining({
          patch: { runtime, runtime_mode: "default", command: "" },
        }),
      }),
    );
  },
);

it("keeps a paused native member stopped when switching to managed", async () => {
  useGroupStore.setState({ runtimeDetectionStatus: "ready" });
  mocks.switchActorRuntime.mockResolvedValue({
    ok: true,
    result: {
      completion: "done",
      start: "stopped",
      from: { runtime: "codex" },
      to: { runtime: "codex" },
    },
  });
  await act(async () => {
    root.render(
      <RuntimeSwitchControls
        groupId="g"
        actor={{ ...actor, enabled: false }}
        targetKind="managed"
        dirty={false}
        disabled={false}
        runtimes={[
          { name: "codex", display_name: "Codex", available: true, recommended_command: "codex" },
        ]}
        profiles={[]}
        profilesBusy={false}
      />,
    );
  });
  await act(async () => button("runtimeSwitch.switch").click());
  expect(mocks.switchActorRuntime).toHaveBeenCalledWith(
    "g",
    "old",
    expect.objectContaining({ target: expect.objectContaining({ start: false }) }),
  );
});

it("switches to the custom runtime after switching back from a Profile draft", async () => {
  useGroupStore.setState({ runtimeDetectionStatus: "ready" });
  const profile: ActorProfile = {
    id: "other",
    name: "Different Profile",
    runtime: "claude",
    scope: "global",
    runner: "pty",
    command: [],
    submit: "enter",
    env: {},
    created_at: "",
    updated_at: "",
    revision: 1,
  };
  mocks.switchActorRuntime.mockResolvedValue({
    ok: true,
    result: {
      completion: "done",
      start: "stopped",
      from: { runtime: "codex" },
      to: { runtime: "codex" },
    },
  });
  await act(async () =>
    root.render(
      <RuntimeSwitchControls
        groupId="g"
        actor={actor}
        targetKind="managed"
        dirty={false}
        disabled={false}
        profiles={[profile]}
        profilesBusy={false}
        runtimes={[
          { name: "codex", display_name: "Codex", available: true, recommended_command: "codex" },
        ]}
      />,
    ),
  );
  await act(async () => button("fromActorProfile").click());
  const select = host.querySelector<HTMLSelectElement>('select[aria-label="actorProfile"]')!;
  await act(async () => {
    select.value = actorProfileIdentityKey(profile);
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await act(async () => button("customAgent").click());
  await act(async () => button("runtimeSwitch.switch").click());
  expect(mocks.switchActorRuntime).toHaveBeenCalledWith(
    "g",
    "old",
    expect.objectContaining({
      target: expect.objectContaining({
        kind: "managed",
        patch: expect.objectContaining({ runtime: "codex" }),
      }),
    }),
  );
});

const switched = {
  ok: true,
  result: {
    completion: "done",
    start: "stopped",
    from: { runtime: "claude" },
    to: { runtime: "codex" },
  },
};
const renderFrom = (current: Actor, targetKind: "native" | "managed") =>
  act(async () =>
    root.render(
      <RuntimeSwitchControls
        groupId="g"
        actor={current}
        targetKind={targetKind}
        dirty={false}
        disabled={false}
        profiles={[]}
        profilesBusy={false}
        runtimes={[
          { name: "codex", display_name: "Codex", available: true, recommended_command: "codex" },
        ]}
      />,
    ),
  );
const managed: Actor = { ...actor, external_session_id: "" };

it("asks before a switch deletes the member's secrets, and does nothing on cancel", async () => {
  mocks.fetchActorPrivateEnvKeys.mockResolvedValue({ ok: true, result: { keys: ["A_KEY"] } });
  mocks.switchActorRuntime.mockResolvedValue(switched);
  await renderFrom(managed, "native");
  await chooseNew();
  await act(async () => button("runtimeSwitch.switch").click());
  expect(host.textContent).toContain("runtimeSwitch.deletesSecrets:A_KEY");
  expect(mocks.switchActorRuntime).not.toHaveBeenCalled();

  await act(async () => button("common:cancel").click());
  expect(host.textContent).not.toContain("runtimeSwitch.deletesSecrets");
  await act(async () => button("runtimeSwitch.switch").click());
  await act(async () => button("runtimeSwitch.deleteAndSwitch").click());
  expect(mocks.switchActorRuntime).toHaveBeenCalledOnce();
});

it("asks when it cannot tell whether secrets would be deleted", async () => {
  mocks.fetchActorPrivateEnvKeys.mockRejectedValue(new Error("offline"));
  await renderFrom(managed, "native");
  await chooseNew();
  await act(async () => button("runtimeSwitch.switch").click());
  expect(host.textContent).toContain("runtimeSwitch.mayDeleteSecrets");
  expect(mocks.switchActorRuntime).not.toHaveBeenCalled();
});

it("switches at once when no secret is lost", async () => {
  useGroupStore.setState({ runtimeDetectionStatus: "ready" });
  mocks.switchActorRuntime.mockResolvedValue(switched);
  // Custom to custom keeps the secrets, so they are not even looked up.
  await renderFrom(managed, "managed");
  await act(async () => button("runtimeSwitch.switch").click());
  expect(mocks.fetchActorPrivateEnvKeys).not.toHaveBeenCalled();
  expect(mocks.switchActorRuntime).toHaveBeenCalledOnce();
});

it("asks when leaving a Profile deletes secrets kept from before it", async () => {
  useGroupStore.setState({ runtimeDetectionStatus: "ready" });
  mocks.fetchActorPrivateEnvKeys.mockResolvedValue({ ok: true, result: { keys: ["OLD_KEY"] } });
  await renderFrom({ ...managed, profile_id: "p" }, "managed");
  await act(async () => button("runtimeSwitch.switch").click());
  expect(host.textContent).toContain("runtimeSwitch.deletesSecrets:OLD_KEY");
  // Without it the daemon refuses to name the secrets of a linked member.
  expect(mocks.fetchActorPrivateEnvKeys).toHaveBeenCalledWith("g", "old", { dormant: true });
  expect(mocks.switchActorRuntime).not.toHaveBeenCalled();
});
