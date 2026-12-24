// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { beforeEach, afterEach, it, expect, vi } from "vite-plus/test";
const mocks = vi.hoisted(() => ({
  fetch: vi.fn(),
  cancel: vi.fn(),
  reset: vi.fn(),
  start: vi.fn(),
  terminal: vi.fn(),
  review: vi.fn(),
  t: (key: string) => key,
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("../../../services/api", () => ({
  fetchSecretaryRuntime: mocks.fetch,
  cancelSecretaryTask: mocks.cancel,
  resetSecretaryRuntime: mocks.reset,
  startSecretaryRuntime: mocks.start,
  getSecretaryTerminalWebSocketUrl: () => "ws://fixture/term",
}));
vi.mock("../../../components/modals/ProcessRecoveryDialog", () => ({
  ProcessRecoveryDialog: (props: { isOpen: boolean; owners: string[] }) => {
    mocks.review(props);
    return props.isOpen ? <div data-review={props.owners.join(",")} /> : null;
  },
}));
vi.mock("../../../features/voice/NativeSessionTerminal", () => ({
  NativeSessionTerminal: (props: {
    generation: string;
    readOnly?: boolean;
    onInterruptChange?: (target: { generation: string; sendInterrupt(): void } | null) => void;
  }) => {
    mocks.terminal(props);
    return <div data-terminal={props.generation} />;
  },
}));
import { useUIStore } from "../../../stores/useUIStore";
import { SecretaryRuntimePanel } from "./SecretaryRuntimePanel";
let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
const ready = { phase: "ready", generation: "session-1", runtime: "codex", native_terminal: true };
const response = (result: object) => ({
  ok: true,
  result: { configured: true, ready: true, readiness_code: null, readiness_error: null, ...result },
});
const render = (active = true, onEdit?: () => void, runtimeSavedRevision?: number) =>
  act(async () =>
    root.render(
      <SecretaryRuntimePanel
        active={active}
        isDark={false}
        onEdit={onEdit}
        runtimeSavedRevision={runtimeSavedRevision}
      />,
    ),
  );
const button = (key: string) =>
  [...host.querySelectorAll("button")].find((b) => b.textContent === key)!;
beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  useUIStore.setState({ canAccessGlobalSettings: true });
  vi.useFakeTimers();
  for (const mock of [mocks.fetch, mocks.cancel, mocks.reset, mocks.start, mocks.terminal])
    mock.mockReset();
  mocks.start.mockResolvedValue({ ok: true, result: { starting: true } });
  mocks.fetch.mockResolvedValue(response(ready));
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.useRealTimers();
});
it("keeps an idle native terminal visible without starting or resetting any work", async () => {
  await render();
  expect(host.querySelector('[data-terminal="session-1"]')).not.toBeNull();
  expect(mocks.terminal.mock.lastCall?.[0].readOnly).toBeFalsy();
  await act(async () => vi.advanceTimersByTimeAsync(4000));
  expect(mocks.fetch).toHaveBeenCalledTimes(3);
  expect(mocks.reset).not.toHaveBeenCalled();
  expect(mocks.cancel).not.toHaveBeenCalled();
  mocks.reset.mockResolvedValue(response({ resetting: true }));
  mocks.fetch.mockResolvedValue(response({ phase: "not_started" }));
  await act(async () => button("voiceSettings.resident.newSession").click());
  expect(mocks.reset).toHaveBeenCalledWith("session-1");
  expect(host.querySelector("[data-terminal]")).toBeNull();
});
it("starts the shared session once when opened idle, so its terminal can show", async () => {
  mocks.fetch.mockResolvedValue(response({ phase: "not_started" }));
  await render();
  expect(mocks.start).toHaveBeenCalledTimes(1);
  mocks.fetch.mockResolvedValue(response(ready));
  await act(async () => vi.advanceTimersByTimeAsync(2000));
  expect(host.querySelector('[data-terminal="session-1"]')).not.toBeNull();
  mocks.fetch.mockResolvedValue(response({ phase: "not_started" }));
  await act(async () => vi.advanceTimersByTimeAsync(4000));
  expect(mocks.start).toHaveBeenCalledTimes(1);
});
it("does not start a session that is not ready or reports a problem", async () => {
  mocks.fetch.mockResolvedValue(
    response({ phase: "not_started", diagnostic: "Claude was not found" }),
  );
  await render();
  expect(mocks.start).not.toHaveBeenCalled();
});
it("shows Claude's confirmation prompt before any session starts, without a reset", async () => {
  mocks.fetch.mockResolvedValue(
    response({ phase: "not_started", generation: "confirm-1", confirmation_terminal: true }),
  );
  await render();
  expect(host.querySelector('[data-terminal="confirm-1"]')).not.toBeNull();
  expect(mocks.terminal.mock.lastCall?.[0].readOnly).toBeFalsy();
  expect(host.querySelector("[data-secretary-confirmation]")).not.toBeNull();
  expect(button("voiceSettings.resident.newSession")).toBeUndefined();
  mocks.fetch.mockResolvedValue(response({ phase: "not_started" }));
  await act(async () => vi.advanceTimersByTimeAsync(2000));
  expect(host.querySelector("[data-terminal]")).toBeNull();
});
it("identifies the actual Group and cancels that fixed task on the ACP surface", async () => {
  mocks.fetch.mockResolvedValue(
    response({
      phase: "working",
      generation: "ACP",
      runtime: "copilot",
      native_terminal: false,
      group_title: "Group B",
      task: {
        task_id: "B-task",
        preview: "Check the budget",
        target: { group_id: "B", kind: "ask" },
      },
      progress: "Checking source data",
    }),
  );
  await render();
  expect(host.textContent).toContain("Group B");
  expect(host.textContent).toContain("Check the budget");
  expect(host.textContent).toContain("Checking source data");
  expect(mocks.terminal).not.toHaveBeenCalled();
  mocks.cancel.mockResolvedValue(response({ cancel_requested: true }));
  await act(async () => button("voiceSettings.cancelTask").click());
  expect(mocks.cancel).toHaveBeenCalledWith("B", "B-task");
});
it("shows a manual terminal turn without borrowing the previous task or allowing a reset", async () => {
  mocks.fetch.mockResolvedValue(response({ ...ready, phase: "working", manual_turn: true }));
  await render();
  expect(host.textContent).toContain("voiceSettings.resident.manualTurn");
  expect(button("voiceSettings.resident.newSession").disabled).toBe(true);
  expect(button("voiceSettings.cancelTask")).toBeUndefined();
  expect(host.querySelector("[data-terminal]")).not.toBeNull();
});
it("rejects a slow older snapshot and pauses observations when hidden", async () => {
  let old!: (value: unknown) => void;
  mocks.fetch.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        old = resolve;
      }),
  );
  await render();
  await act(async () => vi.advanceTimersByTime(2000));
  expect(mocks.fetch).toHaveBeenCalledTimes(1);
  await render(false);
  await render();
  expect(host.textContent).toContain("voiceSettings.resident.phases.ready");
  await act(async () =>
    old(response({ phase: "working", runtime: "copilot", progress: "obsolete" })),
  );
  expect(host.textContent).not.toContain("obsolete");
  await render(false);
  const count = mocks.fetch.mock.calls.length;
  await act(async () => vi.advanceTimersByTime(6000));
  expect(mocks.fetch).toHaveBeenCalledTimes(count);
  expect(mocks.reset).not.toHaveBeenCalled();
});

it("does not expose the shared terminal or poll after admin access is revoked", async () => {
  await render();
  expect(host.querySelector("[data-terminal]")).not.toBeNull();
  await act(async () => useUIStore.setState({ canAccessGlobalSettings: false }));
  const count = mocks.fetch.mock.calls.length;
  await act(async () => vi.advanceTimersByTime(6000));
  expect(mocks.fetch).toHaveBeenCalledTimes(count);
  expect(host.querySelector("[data-terminal]")).toBeNull();
  expect(host.textContent).toContain("voiceSettings.resident.adminOnly");
});
it("offers the daemon's process records for review only while they are pending", async () => {
  await render();
  expect(host.textContent).not.toContain("voiceSettings.resident.processRecoveryPending");
  mocks.fetch.mockResolvedValue(response({ ...ready, process_recovery_pending: true }));
  await act(async () => vi.advanceTimersByTimeAsync(2000));
  expect(host.textContent).toContain("voiceSettings.resident.processRecoveryPending");
  expect(host.querySelector("[data-review]")).toBeNull();
  await act(async () => button("voiceSettings.resident.reviewProcessRecovery").click());
  expect(host.querySelector('[data-review="daemon"]')).not.toBeNull();
  // Reviewing starts no runtime work of its own.
  expect(mocks.reset).not.toHaveBeenCalled();
  expect(mocks.cancel).not.toHaveBeenCalled();
});
it("wires footer Ctrl+C to controllable native terminals and shows Edit only when provided", async () => {
  await render();
  expect(button("common:edit")).toBeUndefined();
  expect(button("⌃C").disabled).toBe(true);
  const sendInterrupt = vi.fn();
  const onInterruptChange = mocks.terminal.mock.lastCall?.[0].onInterruptChange as (
    target: { generation: string; sendInterrupt(): void } | null,
  ) => void;
  await act(async () => onInterruptChange({ generation: "session-1", sendInterrupt }));
  expect(button("⌃C").disabled).toBe(false);
  await act(async () => button("⌃C").click());
  expect(sendInterrupt).toHaveBeenCalledTimes(1);
  await act(async () => onInterruptChange(null));
  expect(button("⌃C").disabled).toBe(true);
  const onEdit = vi.fn();
  await render(true, onEdit);
  await act(async () => button("common:edit").click());
  expect(onEdit).toHaveBeenCalledTimes(1);
});
it("renders ACP activity and progress on the terminal theme ground without Ctrl+C", async () => {
  mocks.fetch.mockResolvedValue(
    response({
      phase: "working",
      generation: "ACP",
      runtime: "antigravity",
      native_terminal: false,
      activity: "Run mcp_cccc_cccc_voice_secretary_task",
      progress: "Drafting summary...",
    }),
  );
  await render();
  const output = host.querySelector<HTMLElement>("[data-secretary-runtime-output]")!;
  expect(output.style.backgroundColor).toBeTruthy();
  expect(output.textContent).toContain("Run mcp_cccc_cccc_voice_secretary_task");
  expect(output.textContent).toContain("Drafting summary...");
  expect(button("⌃C")).toBeUndefined();
});
it("starts the new runtime session when settings are saved while the panel stays open", async () => {
  mocks.fetch.mockResolvedValue(response({ phase: "not_started" }));
  await render(true, undefined, 0);
  expect(mocks.start).toHaveBeenCalledTimes(1);
  mocks.fetch.mockResolvedValue(response(ready));
  await act(async () => vi.advanceTimersByTimeAsync(2000));
  expect(host.querySelector('[data-terminal="session-1"]')).not.toBeNull();
  mocks.fetch.mockResolvedValue(response({ phase: "not_started" }));
  await render(true, undefined, 1);
  expect(mocks.start).toHaveBeenCalledTimes(2);
});
