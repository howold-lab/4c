import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CodexVoiceCallInfo } from "../../services/api";
import { CodexVoiceBridgeAudio } from "./codexVoiceBridgeAudio";
import { CodexVoiceBridgeMedia, offerHasZeroIceCandidates } from "./codexVoiceBridgeMedia";
import { CodexVoiceProviderChannel } from "./codexVoiceProviderChannel";
import { CodexVoiceBrowserSession, resetCodexVoiceTransportPreference } from "./codexVoiceSession";

const mocks = vi.hoisted(() => ({ start: vi.fn(), stop: vi.fn(), ice: vi.fn() }));
vi.mock("../../services/api", () => ({
  startCodexVoiceCall: mocks.start,
  stopCodexVoiceCall: mocks.stop,
  prepareCodexVoiceNotificationOutput: vi.fn(),
  getCodexVoiceWebSocketUrl: (generation: string) => `ws://fixture/events/${generation}`,
  getCodexVoiceMediaWebSocketUrl: (generation: string) => `ws://fixture/media/${generation}`,
}));
vi.mock("./codexVoiceMedia", async (original) => ({
  ...(await original<typeof import("./codexVoiceMedia")>()),
  waitForIceGathering: mocks.ice,
}));

type MockSocket = {
  url: string;
  binaryType: string;
  readyState: number;
  bufferedAmount: number;
  sent: unknown[];
  onopen: ((event: Event) => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onerror: ((event: Event) => void) | null;
  onclose: ((event: { code?: number; reason?: string }) => void) | null;
  send: ReturnType<typeof vi.fn>;
  close: ReturnType<typeof vi.fn>;
};

function installAudioContextMock() {
  let now = 0;
  let onWorkletMessage: ((event: MessageEvent<unknown>) => void) | null = null;
  const createdNodes: Array<{
    start: ReturnType<typeof vi.fn>;
    stop: ReturnType<typeof vi.fn>;
    disconnect: ReturnType<typeof vi.fn>;
    onended: (() => void) | null;
    startedAt?: number;
  }> = [];

  class FakeAudioWorkletNode {
    port = {
      set onmessage(fn: ((event: MessageEvent<unknown>) => void) | null) {
        onWorkletMessage = fn;
      },
      get onmessage() {
        return onWorkletMessage;
      },
    };
    connect = vi.fn();
    disconnect = vi.fn();
  }

  class FakeAudioContext {
    get currentTime() {
      return now;
    }
    destination = {};
    audioWorklet = { addModule: vi.fn(async () => {}) };
    resume = vi.fn(async () => {});
    suspend = vi.fn(async () => {});
    close = vi.fn(async () => {});
    createMediaStreamDestination = () => ({ stream: { getTracks: () => [{ stop: vi.fn() }] } });
    createMediaStreamSource = () => ({ connect: vi.fn(), disconnect: vi.fn() });
    createBuffer = (_channels: number, length: number, sampleRate: number) => ({
      length,
      sampleRate,
      duration: length / sampleRate,
      getChannelData: () => new Float32Array(length),
    });
    createBufferSource = () => {
      const node: {
        buffer: unknown;
        connect: ReturnType<typeof vi.fn>;
        disconnect: ReturnType<typeof vi.fn>;
        start: ReturnType<typeof vi.fn>;
        stop: ReturnType<typeof vi.fn>;
        onended: (() => void) | null;
        startedAt?: number;
      } = {
        buffer: null,
        connect: vi.fn(),
        disconnect: vi.fn(),
        onended: null,
        stop: vi.fn(),
        start: vi.fn((when?: number) => {
          node.startedAt = when;
        }),
      };
      createdNodes.push(node);
      return node;
    };
  }

  vi.stubGlobal("AudioContext", FakeAudioContext);
  vi.stubGlobal("AudioWorkletNode", FakeAudioWorkletNode);

  return {
    advanceTime: (seconds: number) => {
      now += seconds;
    },
    emitCaptureFrame: (buf: ArrayBuffer) => {
      onWorkletMessage?.({ data: buf } as MessageEvent<unknown>);
    },
    createdNodes,
  };
}

function installWebSocketMock(asyncCloseEvent?: {
  code: number;
  reason: string;
  wasClean: boolean;
}) {
  const sockets: MockSocket[] = [];
  class FakeWebSocket {
    static OPEN = 1;
    static CLOSED = 3;
    url: string;
    binaryType = "blob";
    readyState = 1;
    bufferedAmount = 0;
    sent: unknown[] = [];
    onopen: ((event: Event) => void) | null = null;
    onmessage: ((event: { data: unknown }) => void) | null = null;
    onerror: ((event: Event) => void) | null = null;
    onclose: ((event: { code?: number; reason?: string; wasClean?: boolean }) => void) | null =
      null;
    send = vi.fn((data: unknown) => {
      this.sent.push(data);
    });
    close = vi.fn((code?: number, reason?: string) => {
      this.readyState = 3;
      const listener = this.onclose;
      const payload = asyncCloseEvent ?? {
        code: code ?? 1000,
        reason: reason ?? "",
        wasClean: true,
      };
      // 真实浏览器中 close() 会在微任务后异步派发 onclose
      queueMicrotask(() => {
        this.onclose?.(payload);
        if (listener && listener !== this.onclose) listener(payload);
      });
    });
    constructor(url: string) {
      this.url = url;
      sockets.push(this);
    }
  }
  vi.stubGlobal("WebSocket", FakeWebSocket);
  return {
    sockets,
    byKind: (kind: "events" | "media") => sockets.filter((s) => s.url.includes(`/${kind}/`)),
  };
}

function createSessionFixture(
  offerSdp = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=candidate:1 1 udp 1 1.2.3.4 3478 typ host\r\n",
) {
  const track = { stop: vi.fn(), enabled: true };
  const stream = { getTracks: () => [track], getAudioTracks: () => [track] };
  const getUserMedia = vi.fn(async () => stream);
  vi.stubGlobal("navigator", { mediaDevices: { getUserMedia } });
  vi.stubGlobal("window", globalThis);

  const wire = {
    close: vi.fn(),
    send: vi.fn(),
    onmessage: null as ((event: { data: string }) => void) | null,
    readyState: "connecting",
    bufferedAmount: 0,
    bufferedAmountLowThreshold: 0,
    onbufferedamountlow: null as (() => void) | null,
  };
  const peer = {
    addTrack: vi.fn(),
    createDataChannel: () => wire,
    createOffer: vi.fn(async () => ({ type: "offer", sdp: offerSdp })),
    setLocalDescription: vi.fn(async () => {}),
    setRemoteDescription: vi.fn(async () => {}),
    localDescription: { sdp: offerSdp },
    connectionState: "new" as RTCPeerConnectionState,
    onconnectionstatechange: null as (() => void) | null,
    ontrack: null as ((event: RTCTrackEvent) => void) | null,
    close: vi.fn(() => {
      peer.connectionState = "closed";
      const listener = peer.onconnectionstatechange;
      queueMicrotask(() => {
        peer.onconnectionstatechange?.();
        if (listener && listener !== peer.onconnectionstatechange) listener();
      });
    }),
  };
  const peerCtor = vi.fn();
  vi.stubGlobal(
    "RTCPeerConnection",
    class {
      constructor() {
        peerCtor();
        return peer;
      }
    },
  );
  const audio = {
    pause: vi.fn(),
    play: vi.fn(async () => {}),
    setSinkId: vi.fn(async () => {}),
    srcObject: null,
  };
  const callbacks = {
    onPhase: vi.fn(),
    onCall: vi.fn(),
    onAnalyst: vi.fn(),
    onUserTranscript: vi.fn(),
    onAssistantTranscript: vi.fn(),
    onAnalystProgress: vi.fn(),
    onAnalystResult: vi.fn(),
    onPlaybackBlocked: vi.fn(),
    onError: vi.fn(),
  };
  const makeSession = () =>
    new CodexVoiceBrowserSession({
      audio: audio as unknown as HTMLAudioElement,
      preferences: { voice: "cove", inputDeviceId: "", outputDeviceId: "" },
      callbacks,
    });
  return { makeSession, audio, callbacks, peer, peerCtor, wire, getUserMedia, stream };
}

beforeEach(() => {
  resetCodexVoiceTransportPreference();
  mocks.start.mockReset();
  mocks.stop.mockReset().mockResolvedValue({ ok: true, result: { stopped: true } });
  mocks.ice.mockReset().mockResolvedValue(undefined);
});

afterEach(() => {
  resetCodexVoiceTransportPreference();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Codex Voice bridge transport & dynamic fallback", () => {
  it("detects 0-candidate real SDP without misclassifying test fixture strings", () => {
    expect(offerHasZeroIceCandidates("fixture-sdp")).toBe(false);
    expect(offerHasZeroIceCandidates("v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n")).toBe(true);
    expect(
      offerHasZeroIceCandidates(
        "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=candidate:1 1 udp 1 1.2.3.4 3478 typ host\r\n",
      ),
    ).toBe(false);
  });

  it("drops silent frames above 120ms, preserves TCP speech bursts up to 1s, and caps above 1s", () => {
    const audioMock = installAudioContextMock();
    const element = { pause: vi.fn(), play: vi.fn(async () => {}), srcObject: null };
    const bridgeAudio = new CodexVoiceBridgeAudio(element as unknown as HTMLAudioElement, vi.fn());
    // 先喂 12 帧静音（240ms）：超过 120ms 软水位后的静音帧会被直接丢弃，不会触发硬打断
    const silent = new ArrayBuffer(960);
    for (let i = 0; i < 12; i++) {
      bridgeAudio.appendPcm16(silent);
    }
    expect(audioMock.createdNodes.length).toBeLessThan(8);
    expect(audioMock.createdNodes.every((node) => node.stop.mock.calls.length === 0)).toBe(true);

    // 模拟代理卡顿后突发涌入 25 帧有声 PCM16（500ms < 1s 硬水位）：全部保留，绝不吞字
    const speech = new ArrayBuffer(960);
    const view = new DataView(speech);
    for (let i = 0; i < 480; i++) view.setInt16(i * 2, 4000, true);
    for (let i = 0; i < 25; i++) {
      bridgeAudio.appendPcm16(speech);
    }
    expect(audioMock.createdNodes.every((node) => node.stop.mock.calls.length === 0)).toBe(true);

    // 再继续喂 35 帧有声 PCM16（累计 > 1s 硬水位）：超过 1 秒上限时才裁剪旧缓冲
    for (let i = 0; i < 35; i++) {
      bridgeAudio.appendPcm16(speech);
    }
    expect(audioMock.createdNodes.some((node) => node.stop.mock.calls.length > 0)).toBe(true);
    const last = audioMock.createdNodes.at(-1)!;
    expect(last.startedAt).toBeLessThan(0.5);
    bridgeAudio.close();
  });

  it("intercepts cccc.* control frames, gates commands/audio on bridge_ready, and pumps WebSocket backpressure", async () => {
    vi.useFakeTimers();
    const audioMock = installAudioContextMock();
    const wsMock = installWebSocketMock();
    const receivedProviderEvents: unknown[] = [];
    const onFailure = vi.fn();

    const bridge = new CodexVoiceBridgeMedia(onFailure, () => false, vi.fn());
    const element = { pause: vi.fn(), play: vi.fn(async () => {}), srcObject: null };
    bridge.prepareAudio(element as unknown as HTMLAudioElement);

    const providerChannel = new CodexVoiceProviderChannel(
      (data) => receivedProviderEvents.push(data),
      onFailure,
      () => false,
      vi.fn(),
    );
    providerChannel.bind(bridge.channel);

    const stream = { getTracks: () => [], getAudioTracks: () => [] } as unknown as MediaStream;
    const connecting = bridge.connect("gen-1", stream);
    const mediaSocket = wsMock.byKind("media")[0];
    expect(mediaSocket).toBeDefined();

    // bridge_ready 之前不发送任何命令，也不透传 cccc.* 帧
    providerChannel.send({
      type: "session.context.append",
      content: [{ type: "input_text", text: "hi" }],
    });
    expect(mediaSocket.sent).toHaveLength(0);

    mediaSocket.onmessage?.({ data: JSON.stringify({ type: "cccc.unknown_control" }) });
    expect(receivedProviderEvents).toHaveLength(0);

    // 收到 cccc.bridge_ready 后：channel open、刷出待发命令、启动 960B PCM16 上行
    mediaSocket.onmessage?.({ data: JSON.stringify({ type: "cccc.bridge_ready" }) });
    await connecting;
    expect(mediaSocket.sent).toHaveLength(1);
    expect(receivedProviderEvents).toHaveLength(0);

    // 非 cccc.* 文本帧正常进入 providerChannel
    mediaSocket.onmessage?.({
      data: JSON.stringify({ type: "turn.created", turn: { id: "t1", role: "assistant" } }),
    });
    expect(receivedProviderEvents).toHaveLength(1);

    // 麦克风 960B 帧正常作为 Binary 发出，非 960B 帧被拦截以防触发 1008
    audioMock.emitCaptureFrame(new ArrayBuffer(480));
    const pcm = new ArrayBuffer(960);
    audioMock.emitCaptureFrame(pcm);
    expect(mediaSocket.sent).toContain(pcm);
    expect(mediaSocket.sent.filter((item) => item instanceof ArrayBuffer)).toEqual([pcm]);

    // 模拟 WebSocket 背压：先超过阈值，25ms 轮询在 bufferedAmount 降回阈值后触发 onbufferedamountlow
    const lowFired = vi.fn();
    bridge.channel.bufferedAmountLowThreshold = 1024;
    bridge.channel.onbufferedamountlow = lowFired;
    mediaSocket.bufferedAmount = 4096;
    bridge.channel.send(JSON.stringify({ type: "ping" }));
    vi.advanceTimersByTime(50);
    expect(lowFired).not.toHaveBeenCalled();
    mediaSocket.bufferedAmount = 512;
    vi.advanceTimersByTime(30);
    expect(lowFired).toHaveBeenCalledOnce();

    // 收到 cccc.bridge_error 拦截并按精确 code 失败，不交给 providerChannel
    mediaSocket.onmessage?.({
      data: JSON.stringify({ type: "cccc.bridge_error", code: "bridge_proxy_failed" }),
    });
    expect(onFailure).toHaveBeenCalledWith("bridge_proxy_failed");
    expect(receivedProviderEvents).toHaveLength(1);
    bridge.close();
  });

  it("switches directly to bridge when 0 ICE candidates are gathered without creating a doomed webrtc call", async () => {
    installAudioContextMock();
    const wsMock = installWebSocketMock();
    const zeroCandidateOffer = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
    const f = createSessionFixture(zeroCandidateOffer);

    const bridgeCall: CodexVoiceCallInfo = {
      generation: "bridge-direct-1",
      transport: "bridge",
      analyst_generation: null,
      connected: false,
      mode: "assistant",
      voice: "cove",
    };
    mocks.start.mockResolvedValue({
      ok: true,
      result: { call: bridgeCall, analyst: null, answer_sdp: "" },
    });

    const session = f.makeSession();
    const starting = session.start();
    await vi.waitFor(() => expect(wsMock.byKind("events")).toHaveLength(1));
    wsMock
      .byKind("events")[0]
      .onmessage?.({
        data: JSON.stringify({ type: "ready", call: { ...bridgeCall, connected: true } }),
      });
    await vi.waitFor(() => expect(wsMock.byKind("media")).toHaveLength(1));
    wsMock.byKind("media")[0].onmessage?.({ data: JSON.stringify({ type: "cccc.bridge_ready" }) });
    await starting;

    expect(mocks.start).toHaveBeenCalledOnce();
    expect(mocks.start.mock.calls[0][0]).toMatchObject({ transport: "bridge" });
    expect(mocks.start.mock.calls[0][0]).not.toHaveProperty("offerSdp");
    expect(f.callbacks.onPhase).toHaveBeenLastCalledWith("listening");

    await session.stop();

    // 同一页面内存记住降级：下次直接走 bridge，不再创建 RTCPeerConnection
    const callsBefore = f.peerCtor.mock.calls.length;
    const session2 = f.makeSession();
    const starting2 = session2.start();
    await vi.waitFor(() => expect(wsMock.byKind("events")).toHaveLength(2));
    wsMock
      .byKind("events")[1]
      .onmessage?.({
        data: JSON.stringify({ type: "ready", call: { ...bridgeCall, connected: true } }),
      });
    await vi.waitFor(() => expect(wsMock.byKind("media")).toHaveLength(2));
    wsMock.byKind("media")[1].onmessage?.({ data: JSON.stringify({ type: "cccc.bridge_ready" }) });
    await starting2;
    expect(f.peerCtor.mock.calls.length).toBe(callsBefore);
    await session2.stop();
  });

  it("stops the failed direct call, uses a fresh client_session_id, and falls back to bridge once on startup peer_failed", async () => {
    installAudioContextMock();
    const wsMock = installWebSocketMock();
    const f = createSessionFixture();

    const directCall: CodexVoiceCallInfo = {
      generation: "direct-fail-1",
      transport: "webrtc",
      analyst_generation: null,
      connected: false,
      mode: "assistant",
      voice: "cove",
    };
    const bridgeCall: CodexVoiceCallInfo = {
      generation: "bridge-retry-2",
      transport: "bridge",
      analyst_generation: null,
      connected: false,
      mode: "assistant",
      voice: "cove",
    };
    mocks.start
      .mockResolvedValueOnce({
        ok: true,
        result: { call: directCall, analyst: null, answer_sdp: "fixture-answer" },
      })
      .mockResolvedValueOnce({
        ok: true,
        result: { call: bridgeCall, analyst: null, answer_sdp: "" },
      });

    let deleteCompleted = false;
    mocks.stop.mockImplementationOnce(async () => {
      await Promise.resolve();
      deleteCompleted = true;
      return { ok: true, result: { stopped: true } };
    });

    f.peer.setRemoteDescription.mockImplementation(async () => {
      f.peer.connectionState = "failed";
      f.peer.onconnectionstatechange?.();
    });

    const session = f.makeSession();
    const starting = session.start();
    await vi.waitFor(() => expect(wsMock.byKind("events")).toHaveLength(1));
    wsMock
      .byKind("events")[0]
      .onmessage?.({
        data: JSON.stringify({ type: "ready", call: { ...directCall, connected: true } }),
      });

    // 等降级重试建立第 2 条 /events 和 /media，并确认 DELETE 已先完成
    await vi.waitFor(() => expect(wsMock.byKind("events")).toHaveLength(2));
    expect(deleteCompleted).toBe(true);
    expect(mocks.stop).toHaveBeenCalledWith("direct-fail-1");
    wsMock
      .byKind("events")[1]
      .onmessage?.({
        data: JSON.stringify({ type: "ready", call: { ...bridgeCall, connected: true } }),
      });
    await vi.waitFor(() => expect(wsMock.byKind("media")).toHaveLength(1));
    wsMock.byKind("media")[0].onmessage?.({ data: JSON.stringify({ type: "cccc.bridge_ready" }) });
    await starting;

    expect(mocks.start).toHaveBeenCalledTimes(2);
    const firstArgs = mocks.start.mock.calls[0][0];
    const secondArgs = mocks.start.mock.calls[1][0];
    expect(firstArgs.offerSdp).toBeTruthy();
    expect(secondArgs.transport).toBe("bridge");
    expect(secondArgs.offerSdp).toBeUndefined();
    expect(secondArgs.clientSessionId).not.toBe(firstArgs.clientSessionId);
    expect(f.callbacks.onError).not.toHaveBeenCalled();
    expect(f.callbacks.onPhase).toHaveBeenLastCalledWith("listening");

    await session.stop();
  });

  it.each([
    "codex_voice_busy",
    "codex_voice_realtime_auth_failed",
    "codex_voice_realtime_connection_failed",
  ])("does not fall back to bridge on non-transport start error (%s)", async (code) => {
    installAudioContextMock();
    installWebSocketMock();
    const f = createSessionFixture();
    mocks.start.mockResolvedValueOnce({ ok: false, error: { code, message: code } });
    const session = f.makeSession();
    await expect(session.start()).rejects.toThrow(code);
    expect(mocks.start).toHaveBeenCalledOnce();
    expect(f.callbacks.onError).toHaveBeenCalledExactlyOnceWith(code);
  });

  it("preserves peer_failed when an older server rejects transport=bridge with bad_request", async () => {
    installAudioContextMock();
    const wsMock = installWebSocketMock();
    const f = createSessionFixture();
    const directCall: CodexVoiceCallInfo = {
      generation: "direct-old-server",
      transport: "webrtc",
      analyst_generation: null,
      connected: false,
      mode: "assistant",
      voice: "cove",
    };
    mocks.start
      .mockResolvedValueOnce({
        ok: true,
        result: { call: directCall, analyst: null, answer_sdp: "fixture-answer" },
      })
      .mockResolvedValueOnce({
        ok: false,
        error: { code: "bad_request", message: "offer_sdp is required for Codex" },
      });
    f.peer.setRemoteDescription.mockImplementation(async () => {
      f.peer.connectionState = "failed";
      f.peer.onconnectionstatechange?.();
    });

    const session = f.makeSession();
    const starting = session.start();
    await vi.waitFor(() => expect(wsMock.byKind("events")).toHaveLength(1));
    wsMock
      .byKind("events")[0]
      .onmessage?.({
        data: JSON.stringify({ type: "ready", call: { ...directCall, connected: true } }),
      });
    await expect(starting).rejects.toThrow("peer_failed");
    expect(f.callbacks.onError).toHaveBeenCalledExactlyOnceWith("peer_failed");
  });

  it("does not fall back when an already-connected direct call disconnects mid-call", async () => {
    installAudioContextMock();
    const wsMock = installWebSocketMock();
    const f = createSessionFixture();
    const directCall: CodexVoiceCallInfo = {
      generation: "direct-connected",
      transport: "webrtc",
      analyst_generation: null,
      connected: false,
      mode: "assistant",
      voice: "cove",
    };
    mocks.start.mockResolvedValueOnce({
      ok: true,
      result: { call: directCall, analyst: null, answer_sdp: "fixture-answer" },
    });

    const session = f.makeSession();
    const starting = session.start();
    await vi.waitFor(() => expect(wsMock.byKind("events")).toHaveLength(1));
    f.wire.readyState = "open";
    wsMock
      .byKind("events")[0]
      .onmessage?.({
        data: JSON.stringify({ type: "ready", call: { ...directCall, connected: true } }),
      });
    await starting;

    f.peer.connectionState = "failed";
    f.peer.onconnectionstatechange?.();
    await vi.waitFor(() => expect(mocks.stop).toHaveBeenCalledExactlyOnceWith("direct-connected"));
    expect(mocks.start).toHaveBeenCalledOnce();
    expect(f.callbacks.onError).toHaveBeenCalledExactlyOnceWith("peer_closed", undefined);
  });

  it("ends cleanly without bridge_closed error when /media closes with 1000 voice_call_ended", async () => {
    installAudioContextMock();
    const wsMock = installWebSocketMock();
    const onFailure = vi.fn();
    const onEnded = vi.fn();

    const bridge = new CodexVoiceBridgeMedia(onFailure, () => false, vi.fn(), onEnded);
    const element = { pause: vi.fn(), play: vi.fn(async () => {}), srcObject: null };
    bridge.prepareAudio(element as unknown as HTMLAudioElement);

    const stream = { getTracks: () => [], getAudioTracks: () => [] } as unknown as MediaStream;
    const connecting = bridge.connect("gen-end", stream);
    const mediaSocket = wsMock.byKind("media")[0];
    mediaSocket.onmessage?.({ data: JSON.stringify({ type: "cccc.bridge_ready" }) });
    await connecting;

    mediaSocket.onclose?.({ code: 1000, reason: "voice_call_ended" });
    expect(onEnded).toHaveBeenCalledExactlyOnceWith("call_stopped");
    expect(onFailure).not.toHaveBeenCalled();
  });

  it.each([
    { label: "1006 abnormal close", event: { code: 1006, reason: "", wasClean: false } },
    { label: "1000 call_stopped", event: { code: 1000, reason: "call_stopped", wasClean: true } },
  ])(
    "falls back after 4s even when closing the old /events fires async $label and old peer fires closed",
    async ({ event }) => {
      vi.useFakeTimers();
      installAudioContextMock();
      const wsMock = installWebSocketMock(event);
      const f = createSessionFixture();

      const directCall: CodexVoiceCallInfo = {
        generation: "direct-stall-1",
        transport: "webrtc",
        analyst_generation: null,
        connected: false,
        mode: "assistant",
        voice: "cove",
      };
      const bridgeCall: CodexVoiceCallInfo = {
        generation: "bridge-after-4s",
        transport: "bridge",
        analyst_generation: null,
        connected: false,
        mode: "assistant",
        voice: "cove",
      };
      mocks.start
        .mockResolvedValueOnce({
          ok: true,
          result: { call: directCall, analyst: null, answer_sdp: "fixture-answer" },
        })
        .mockResolvedValueOnce({
          ok: true,
          result: { call: bridgeCall, analyst: null, answer_sdp: "" },
        });

      const session = f.makeSession();
      const starting = session.start();
      await vi.advanceTimersByTimeAsync(0);
      expect(mocks.ice).toHaveBeenCalledWith(f.peer, 4000);
      expect(wsMock.byKind("events")).toHaveLength(1);
      wsMock
        .byKind("events")[0]
        .onmessage?.({
          data: JSON.stringify({ type: "ready", call: { ...directCall, connected: true } }),
        });
      await vi.advanceTimersByTimeAsync(3900);
      // 3.9s 时尚未超时降级
      expect(mocks.start).toHaveBeenCalledTimes(1);

      // 4.0s 时快速超时，拆旧 /events（异步触发 1006 或 1000 call_stopped）+ DELETE 原通话并自动切 bridge
      await vi.advanceTimersByTimeAsync(200);
      expect(mocks.stop).toHaveBeenCalledWith("direct-stall-1");
      expect(mocks.start).toHaveBeenCalledTimes(2);
      expect(mocks.start.mock.calls[1][0]).toMatchObject({ transport: "bridge" });

      wsMock
        .byKind("events")[1]
        .onmessage?.({
          data: JSON.stringify({ type: "ready", call: { ...bridgeCall, connected: true } }),
        });
      await vi.advanceTimersByTimeAsync(0);
      wsMock
        .byKind("media")[0]
        .onmessage?.({ data: JSON.stringify({ type: "cccc.bridge_ready" }) });
      await starting;

      // 模拟旧 peer 在新通话已进入 listening 后才晚到 closed 事件，不应打断新通话
      f.peer.onconnectionstatechange?.();
      await vi.advanceTimersByTimeAsync(0);
      expect(f.callbacks.onError).not.toHaveBeenCalled();
      expect(f.callbacks.onPhase).toHaveBeenLastCalledWith("listening");
      await session.stop();
    },
  );

  it("keeps the full 12s/15s direct timeouts when AudioWorklet bridge is unavailable", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("AudioWorkletNode", undefined);
    const wsMock = installWebSocketMock();
    const f = createSessionFixture();
    const directCall: CodexVoiceCallInfo = {
      generation: "direct-no-worklet",
      transport: "webrtc",
      analyst_generation: null,
      connected: false,
      mode: "assistant",
      voice: "cove",
    };
    mocks.start.mockResolvedValueOnce({
      ok: true,
      result: { call: directCall, analyst: null, answer_sdp: "fixture-answer" },
    });

    const session = f.makeSession();
    const starting = session.start();
    const caught = starting.catch((e) => e);
    await vi.advanceTimersByTimeAsync(0);
    expect(mocks.ice).toHaveBeenCalledWith(f.peer, undefined);
    wsMock
      .byKind("events")[0]
      .onmessage?.({
        data: JSON.stringify({ type: "ready", call: { ...directCall, connected: true } }),
      });
    // 5s 时不会提前超时
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.callbacks.onError).not.toHaveBeenCalled();

    // 15s 后才报 peer_timeout 且不尝试降级 bridge
    await vi.advanceTimersByTimeAsync(10100);
    const err = await caught;
    expect(err).toBeInstanceOf(Error);
    expect((err as Error).message).toContain("peer_timeout");
    expect(mocks.start).toHaveBeenCalledOnce();
    expect(f.callbacks.onError).toHaveBeenCalledExactlyOnceWith("peer_timeout");
  });
});
