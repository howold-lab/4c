import { afterEach, expect, it, vi } from "vitest";
import { CodexVoiceEventSocket } from "./codexVoiceEventSocket";
import type { CodexVoiceCallInfo } from "../../services/api";

vi.mock("../../services/api", () => ({ getCodexVoiceWebSocketUrl: () => "ws://fixture" }));

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function openFixture() {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("document", { visibilityState: "hidden" });
  const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  const socket = {
    onmessage: null as ((event: { data: string }) => void) | null,
    onerror: null as (() => void) | null,
    onclose: null as ((event: Partial<CloseEvent>) => void) | null,
    send: vi.fn(),
    close: vi.fn(),
    readyState: 1,
  };
  vi.stubGlobal(
    "WebSocket",
    class {
      static OPEN = 1;
      constructor() {
        return socket;
      }
    },
  );
  const failed = vi.fn();
  const ended = vi.fn();
  const onMessage = vi.fn();
  const client = new CodexVoiceEventSocket(
    { generation: "fixture-generation" } as CodexVoiceCallInfo,
    onMessage,
    failed,
    () => false,
    ended,
  );
  const ready = client.connect();
  const message = (value: unknown) => socket.onmessage?.({ data: JSON.stringify(value) });
  message({ type: "ready" });
  return { client, socket, failed, ended, onMessage, ready, message, warn };
}

it("preserves a server failure on close and records only safe close metadata", async () => {
  const { socket, failed, ended, onMessage, ready, message, warn } = openFixture();
  await ready;
  expect(onMessage).toHaveBeenCalledExactlyOnceWith({ type: "ready" });
  message({ type: "ready" });
  expect(onMessage).toHaveBeenCalledTimes(1);
  message({ type: "error", code: "analyst_disconnected" });
  socket.onclose?.({ code: 1006, reason: "private close reason", wasClean: false });
  expect(failed).toHaveBeenCalledExactlyOnceWith("analyst_disconnected");
  expect(ended).not.toHaveBeenCalled();
  expect(warn).toHaveBeenCalledWith(
    "Codex Voice control connection ended",
    expect.objectContaining({
      generation: "fixture-generation",
      close_code: 1006,
      was_clean: false,
    }),
  );
  expect(JSON.stringify(warn.mock.calls)).not.toContain("private close reason");
  await vi.advanceTimersByTimeAsync(30_000);
  expect(socket.send).not.toHaveBeenCalled();
});

it.each(["call_stopped", "server_shutdown"])(
  "treats a normal %s close as the call ending",
  async (reason) => {
    const { socket, ready, ended, failed } = openFixture();
    await ready;
    socket.onclose?.({ code: 1000, reason, wasClean: true });
    expect(ended).toHaveBeenCalledExactlyOnceWith(reason);
    expect(failed).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(socket.send).not.toHaveBeenCalled();
  },
);

it.each([
  { code: 1006, reason: "", wasClean: false },
  { code: 1000, reason: "call_stopped", wasClean: true },
])("ignores late close ($code $reason) after intentional close()", async (closeEvent) => {
  const { client, socket, ready, ended, failed } = openFixture();
  await ready;
  const savedOnClose = socket.onclose;
  client.close();
  expect(socket.onclose).toBeNull();
  // 即使底层提前抓住了旧引用并异步派发 onclose，也不应触发失败或结束回调
  savedOnClose?.(closeEvent);
  expect(failed).not.toHaveBeenCalled();
  expect(ended).not.toHaveBeenCalled();
});

it("settles pending connect() when close() is called before ready", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("window", globalThis);
  const socket = {
    onmessage: null as ((event: { data: string }) => void) | null,
    onerror: null as (() => void) | null,
    onclose: null as ((event: Partial<CloseEvent>) => void) | null,
    send: vi.fn(),
    close: vi.fn(),
    readyState: 1,
  };
  vi.stubGlobal(
    "WebSocket",
    class {
      static OPEN = 1;
      constructor() {
        return socket;
      }
    },
  );
  const failed = vi.fn();
  const ended = vi.fn();
  const client = new CodexVoiceEventSocket(
    { generation: "pending-close" } as CodexVoiceCallInfo,
    vi.fn(),
    failed,
    () => false,
    ended,
  );
  const pending = client.connect();
  client.close();
  await expect(pending).rejects.toThrow("event_stream_setup_closed");
  expect(failed).not.toHaveBeenCalled();
  expect(ended).not.toHaveBeenCalled();
});
