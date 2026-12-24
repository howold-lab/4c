import { afterEach, describe, expect, it, vi } from "vitest";
import { CodexVoiceProviderChannel } from "./codexVoiceProviderChannel";
import { failure } from "./codexVoiceProtocol";

afterEach(() => vi.useRealTimers());

function fixture(readyState: RTCDataChannelState = "open") {
  vi.useFakeTimers();
  const failed = vi.fn();
  const unconfirmed = vi.fn();
  const wire = { readyState, send: vi.fn(), close: vi.fn(), onopen: null as null | (() => void) };
  const channel = new CodexVoiceProviderChannel(vi.fn(), failed, () => false, unconfirmed);
  channel.bind(wire as unknown as RTCDataChannel);
  return { wire, channel, failed, unconfirmed };
}

describe("Realtime context delivery receipts", () => {
  it.each(["queued", "unconfirmed"])(
    "retains the rejected result on %s overflow before teardown",
    (stage) => {
      vi.useFakeTimers();
      let unsent: string[] = [];
      const failed = vi.fn(() => {
        unsent = channel.unsentResultIds();
        channel.close();
      });
      const channel = new CodexVoiceProviderChannel(vi.fn(), failed, () => false, vi.fn());
      const wire = { readyState: "open", send: vi.fn(), close: vi.fn() };
      channel.bind(wire as unknown as RTCDataChannel);
      for (let i = 0; i <= 1024; i++) {
        channel.send(speakable("Result"), `result-${i}`);
        if (stage === "unconfirmed") {
          vi.advanceTimersByTime(150);
          if (i < 1024) {
            channel.observe(turn("turn.created", `speech-${i}`));
            channel.observe(turn("turn.done", `speech-${i}`));
          }
        }
      }
      expect(failed).toHaveBeenCalledExactlyOnceWith("provider_command_overflow");
      expect(unsent).toEqual(
        stage === "queued"
          ? Array.from({ length: 1025 }, (_, i) => `result-${i}`)
          : ["result-1024"],
      );
      expect(wire.send).toHaveBeenCalledTimes(stage === "queued" ? 0 : 1024);
      expect(vi.getTimerCount()).toBe(0);
    },
  );

  it("checks policy, waits out a turn that starts during the check, and strips host metadata", async () => {
    vi.useFakeTimers();
    let resolve: ((value: unknown) => void) | undefined;
    const prepare = vi.fn(
      () =>
        new Promise<unknown>((done) => {
          resolve = done;
        }),
    );
    const submitted = vi.fn();
    const wire = { readyState: "open", send: vi.fn(), close: vi.fn() };
    const channel = new CodexVoiceProviderChannel(
      vi.fn(),
      vi.fn(),
      () => false,
      vi.fn(),
      submitted,
      prepare,
    );
    channel.bind(wire as unknown as RTCDataChannel);
    channel.send(speakable("Unreviewed text"), "result-1", true);
    vi.advanceTimersByTime(150);
    expect(channel.unsentResultIds()).toEqual(["result-1"]);
    channel.observe(turn("turn.created", "user", "user"));
    resolve?.(speakable("Latest permitted text"));
    await vi.advanceTimersByTimeAsync(0);
    expect(prepare).toHaveBeenCalledTimes(1);
    // The user started speaking during the check: the notification waits, still unsent.
    expect(wire.send).not.toHaveBeenCalled();
    expect(channel.unsentResultIds()).toEqual(["result-1"]);
    // An ordinary receipt queued behind it is not held up.
    channel.send(speakable("Recorded for Review."));
    await vi.advanceTimersByTimeAsync(150);
    expect(wire.send).toHaveBeenCalledTimes(1);
    expect(JSON.parse(wire.send.mock.calls[0][0])).toEqual(speakable("Recorded for Review."));
    expect(prepare).toHaveBeenCalledTimes(1);
    channel.observe(turn("turn.done", "user", "user"));
    await vi.advanceTimersByTimeAsync(150);
    // Once quiet it is checked again, then sent without the host's metadata.
    expect(prepare).toHaveBeenCalledTimes(2);
    resolve?.(speakable("Latest permitted text"));
    await vi.advanceTimersByTimeAsync(0);
    expect(JSON.parse(wire.send.mock.calls[1][0])).toEqual(speakable("Latest permitted text"));
    expect(submitted).toHaveBeenCalledWith("result-1");
    expect(channel.unsentResultIds()).toEqual([]);
    channel.close();
  });

  it("waits for an ended turn, however long, and lets a newer turn replace an unfinished one", () => {
    const { channel, wire } = fixture();
    const opened = (id: string, start_ms?: number) =>
      channel.observe({ type: "turn.created", turn: { id, role: "assistant", start_ms } });
    opened("unfinished", 1000);
    channel.send(speakable("Report"), "result-1", true);
    // Time alone proves nothing: a user can speak for longer than this.
    vi.advanceTimersByTime(61_000);
    expect(wire.send).not.toHaveBeenCalled();
    // Neither a turn without a range nor one that starts earlier takes its place.
    opened("no-range");
    opened("earlier", 500);
    channel.observe(turn("turn.done", "earlier", "assistant"));
    vi.advanceTimersByTime(150);
    expect(wire.send).not.toHaveBeenCalled();
    // A provably later turn does; the unfinished turn's late end then proves nothing.
    opened("later", 4000);
    channel.observe(turn("turn.done", "unfinished", "assistant"));
    vi.advanceTimersByTime(150);
    expect(wire.send).not.toHaveBeenCalled();
    channel.observe(turn("turn.done", "later", "assistant"));
    vi.advanceTimersByTime(150);
    // The turn without a range still waits for its own end.
    expect(wire.send).not.toHaveBeenCalled();
    channel.observe(turn("turn.done", "no-range", "assistant"));
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(1);
    channel.close();
  });

  it("keeps waiting for a turn without an audio start until that turn ends", () => {
    const { channel, wire } = fixture();
    channel.observe({ type: "turn.created", turn: { id: "ranged", role: "user", start_ms: 100 } });
    channel.observe({ type: "turn.created", turn: { id: "unranged", role: "user" } });
    channel.send(speakable("Report"), "result-1", true);
    channel.observe(turn("turn.done", "ranged", "user"));
    vi.advanceTimersByTime(150);
    expect(wire.send).not.toHaveBeenCalled();
    channel.observe(turn("turn.done", "unranged", "user"));
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(1);
    channel.close();
  });

  it("lets other output go while a notification's check is out or retrying", async () => {
    vi.useFakeTimers();
    let answer: ((value: unknown) => void) | undefined;
    const prepare = vi
      .fn()
      .mockReturnValueOnce(new Promise<unknown>(() => {}))
      .mockRejectedValueOnce(failure("network_error"))
      .mockImplementation(
        () =>
          new Promise<unknown>((done) => {
            answer = done;
          }),
      );
    const failed = vi.fn();
    const wire = { readyState: "open", send: vi.fn(), close: vi.fn() };
    const channel = new CodexVoiceProviderChannel(
      vi.fn(),
      failed,
      () => false,
      vi.fn(),
      vi.fn(),
      prepare,
    );
    channel.bind(wire as unknown as RTCDataChannel);
    // A check that never answers does not hold a receipt queued behind it, even one queued
    // before the check started.
    channel.send(speakable("Report"), "result-1");
    channel.send(speakable("Recorded for Review."));
    await vi.advanceTimersByTimeAsync(150);
    expect(prepare).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(150);
    expect(wire.send).toHaveBeenCalledTimes(1);
    expect(JSON.parse(wire.send.mock.calls[0][0])).toEqual(speakable("Recorded for Review."));
    // One check at a time: a second result waits for the first.
    channel.send(speakable("Second report"), "result-2");
    await vi.advanceTimersByTimeAsync(150);
    expect(prepare).toHaveBeenCalledTimes(1);
    expect(channel.unsentResultIds()).toEqual(["result-2", "result-1"]);
    channel.close();

    // A check waiting to retry does not hold receipts either.
    const retrying = new CodexVoiceProviderChannel(
      vi.fn(),
      failed,
      () => false,
      vi.fn(),
      vi.fn(),
      prepare,
    );
    const retryWire = { readyState: "open", send: vi.fn(), close: vi.fn() };
    retrying.bind(retryWire as unknown as RTCDataChannel);
    retrying.send(speakable("Report"), "result-3");
    await vi.advanceTimersByTimeAsync(150);
    expect(prepare).toHaveBeenCalledTimes(2);
    retrying.send(speakable("Recorded for Beta."));
    await vi.advanceTimersByTimeAsync(150);
    expect(JSON.parse(retryWire.send.mock.calls[0][0])).toEqual(speakable("Recorded for Beta."));
    await vi.advanceTimersByTimeAsync(1000);
    expect(prepare).toHaveBeenCalledTimes(3);
    answer?.(speakable("Report"));
    await vi.advanceTimersByTimeAsync(0);
    expect(retryWire.send).toHaveBeenCalledTimes(2);
    expect(failed).not.toHaveBeenCalled();
    retrying.close();
  });

  it("holds notification output while the host pauses it, and resumes in order", () => {
    const { channel, wire } = fixture();
    channel.setNotificationsPaused(true);
    channel.send(speakable("Report"), "result-1", true);
    vi.advanceTimersByTime(300);
    expect(wire.send).not.toHaveBeenCalled();
    expect(channel.unsentResultIds()).toEqual(["result-1"]);
    channel.setNotificationsPaused(false);
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(1);
    expect(channel.unsentResultIds()).toEqual([]);
    channel.close();
  });

  const speakable = (text: string, delegation?: string) => ({
    type: delegation ? "delegation.context.append" : "session.context.append",
    ...(delegation ? { delegation_item_id: delegation } : {}),
    channel: "speakable",
    content: [{ type: "input_text", text }],
  });
  const turn = (type: "turn.created" | "turn.done", id: string, role = "assistant") => ({
    type,
    turn: { id, role },
  });

  it("only retries network preflight failures and preserves the unsent result on teardown", async () => {
    vi.useFakeTimers();
    const outcomes = [];
    for (const [code, attempts] of [
      ["network_error", 4],
      ["unauthorized", 1],
      ["bad_request", 1],
      ["http_error", 1],
    ] as const) {
      const prepare = vi.fn().mockRejectedValue(failure(code));
      const failed = vi.fn();
      const wire = { readyState: "open", send: vi.fn(), close: vi.fn() };
      const channel = new CodexVoiceProviderChannel(
        vi.fn(),
        failed,
        () => false,
        vi.fn(),
        vi.fn(),
        prepare,
      );
      channel.bind(wire as unknown as RTCDataChannel);
      channel.send(speakable("Retained."), "result");
      await vi.advanceTimersByTimeAsync(30_000);
      expect(prepare, code).toHaveBeenCalledTimes(attempts);
      outcomes.push({
        code,
        failed: failed.mock.calls,
        unsent: channel.unsentResultIds(),
        sent: wire.send.mock.calls.length,
      });
      channel.close();
    }
    expect(outcomes).toEqual(
      ["network_error", "unauthorized", "bad_request", "http_error"].map((code) => ({
        code,
        failed: [["notification_output_prepare_failed"]],
        unsent: ["result"],
        sent: 0,
      })),
    );
  });

  it("cancels a pending preflight on close", async () => {
    vi.useFakeTimers();
    const failed = vi.fn();
    let signal: AbortSignal | undefined;
    const prepare = vi.fn(
      (_id, nextSignal: AbortSignal) =>
        new Promise((_resolve, reject) => {
          signal = nextSignal;
          nextSignal.addEventListener("abort", () => reject(failure("network_error")), {
            once: true,
          });
        }),
    );
    const channel = new CodexVoiceProviderChannel(
      vi.fn(),
      failed,
      () => false,
      vi.fn(),
      vi.fn(),
      prepare,
    );
    channel.bind({
      readyState: "open",
      send: vi.fn(),
      close: vi.fn(),
    } as unknown as RTCDataChannel);
    channel.send(speakable("Pending."), "result");
    await vi.advanceTimersByTimeAsync(150);
    channel.close();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(signal?.aborted).toBe(true);
    expect(prepare).toHaveBeenCalledTimes(1);
    expect(failed).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("cancels a scheduled preflight retry on close", async () => {
    vi.useFakeTimers();
    const prepare = vi.fn().mockRejectedValue(failure("network_error"));
    const channel = new CodexVoiceProviderChannel(
      vi.fn(),
      vi.fn(),
      () => false,
      vi.fn(),
      vi.fn(),
      prepare,
    );
    channel.bind({
      readyState: "open",
      send: vi.fn(),
      close: vi.fn(),
    } as unknown as RTCDataChannel);
    channel.send(speakable("Pending."), "result");
    await vi.advanceTimersByTimeAsync(150);
    expect(channel.outputStatus().blocked).toBe("retrying");
    channel.close();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(prepare).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("does not turn user speech into a barrier for context or control commands", () => {
    const { channel, wire } = fixture();
    channel.observe(turn("turn.created", "user-1", "user"));
    channel.send(speakable("A result."));
    channel.send({ type: "unrelated_control" });
    expect(wire.send).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(2);
    channel.observe(turn("turn.done", "user-1", "user"));
    // The provider controls speech without changing the delivered context.
    channel.observe(turn("turn.created", "answer"));
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(2);
    channel.observe(turn("turn.done", "answer"));
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(2);
    channel.close();
  });

  it("warns about a missing receipt without replaying or disconnecting", () => {
    const { wire, channel, failed, unconfirmed } = fixture();
    channel.send({ type: "delegation.context.append" });
    expect(channel.observe({ type: "session.context.appended" })).toBe(false);
    vi.advanceTimersByTime(30_000);
    expect(unconfirmed).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(60_000);
    expect(unconfirmed).toHaveBeenCalledTimes(1);
    expect(wire.send).toHaveBeenCalledTimes(1);
    expect(wire.close).not.toHaveBeenCalled();
    expect(failed).not.toHaveBeenCalled();
    channel.observe({ type: "delegation.context.appended" });
    expect(channel.receipt().pending).toBe(0);
    channel.send({ type: "session.context.append" });
    vi.advanceTimersByTime(30_000);
    expect(unconfirmed).toHaveBeenCalledTimes(2);
    channel.close();
  });

  it("starts receipt timeout only when the command is sent and cancels it on close", () => {
    const { wire, channel, unconfirmed } = fixture("connecting");
    channel.send({ type: "session.context.append" });
    vi.advanceTimersByTime(10_000);
    expect(unconfirmed).not.toHaveBeenCalled();
    expect(channel.receipt().sent).toBe(0);
    wire.readyState = "open";
    wire.onopen?.();
    expect(channel.receipt().pending).toBe(1);
    channel.close();
    vi.advanceTimersByTime(60_000);
    expect(unconfirmed).not.toHaveBeenCalled();
  });
  it("sends a host switch at once and holds context of its kind until the host settles it", () => {
    const { channel, wire, failed } = fixture();
    // An update waiting to be paced does not hold the switch back.
    channel.send(speakable("Queued update."), "result-1");
    const switchContext = speakable("Current agent: Review.");
    expect(channel.sendSwitchContext(switchContext, "switch-1")).toBe(true);
    expect(wire.send).toHaveBeenCalledTimes(1);
    expect(JSON.parse(wire.send.mock.calls[0][0])).toEqual(switchContext);
    // Until the host settles the switch, context of its kind waits; other kinds do not.
    const silent = { type: "session.context.append", content: [{ type: "input_text", text: "x" }] };
    channel.send(silent);
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(1);
    channel.send({ type: "delegation.context.append", delegation_item_id: "d1" });
    expect(wire.send).toHaveBeenCalledTimes(2);
    channel.observe({ type: "session.context.appended", start_ms: 12200, end_ms: 12400 });
    expect(channel.takeContextAck()).toEqual({
      type: "session.context.appended",
      start_ms: 12200,
      end_ms: 12400,
      switch_request_id: "switch-1",
    });
    expect(channel.takeContextAck()).toBeNull();
    // The provider's receipt is evidence for the host, not a release.
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(2);
    channel.releaseSwitch("another-switch");
    expect(wire.send).toHaveBeenCalledTimes(2);
    // The host's settlement resumes what waited, in order; later receipts name no switch.
    channel.releaseSwitch("switch-1");
    expect(JSON.parse(wire.send.mock.calls[2][0])).toEqual(silent);
    vi.advanceTimersByTime(150);
    expect(wire.send).toHaveBeenCalledTimes(4);
    channel.observe({ type: "session.context.appended", start_ms: "soon" });
    expect(channel.takeContextAck()).toEqual({ type: "session.context.appended" });
    expect(failed).not.toHaveBeenCalled();
    channel.close();
  });

  it("does not send a host switch that cannot be placed now, and keeps nothing for later", () => {
    const { channel, wire } = fixture("connecting");
    expect(channel.sendSwitchContext(speakable("Current agent: Chet."), "switch-1")).toBe(false);
    wire.readyState = "open";
    wire.onopen?.();
    expect(wire.send).not.toHaveBeenCalled();
    // Only one frame of session context can carry a switch.
    expect(channel.sendSwitchContext(speakable("x".repeat(501)), "switch-2")).toBe(false);
    expect(channel.sendSwitchContext(speakable("Current agent: Chet.", "d1"), "switch-3")).toBe(
      false,
    );
    expect(wire.send).not.toHaveBeenCalled();
    // An earlier receipt of the same kind still open would make the switch's receipt ambiguous.
    channel.send({ type: "session.context.append" });
    expect(channel.sendSwitchContext(speakable("Current agent: Chet."), "switch-4")).toBe(false);
    channel.observe({ type: "session.context.appended" });
    // One switch at a time.
    expect(channel.sendSwitchContext(speakable("Current agent: Chet."), "switch-5")).toBe(true);
    channel.observe({ type: "session.context.appended" });
    expect(channel.sendSwitchContext(speakable("Current agent: Review."), "switch-6")).toBe(false);
    expect(wire.send).toHaveBeenCalledTimes(2);
    channel.close();
  });
});
