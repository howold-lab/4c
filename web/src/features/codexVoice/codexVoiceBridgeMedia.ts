import { getCodexVoiceMediaWebSocketUrl } from "../../services/api";
import { CodexVoiceBridgeAudio } from "./codexVoiceBridgeAudio";
import { asRecord, failure, normalizedErrorCode } from "./codexVoiceProtocol";
import type { ProviderDataChannel } from "./codexVoiceProviderChannel";
import type { CodexVoiceEndReason } from "./codexVoiceTypes";

const BRIDGE_READY_TIMEOUT_MS = 15_000;
const BACKPRESSURE_POLL_MS = 25;
/** 契约规定的单帧 PCM16 音频字节数：24kHz 单声道 20ms = 480 samples * 2 bytes = 960 bytes。 */
const PCM_FRAME_BYTES = 960;
/** 上行实时音频发包背压上限，超出时丢弃最新采集帧以保证实时性并给控制文本帧留出空间。 */
const MAX_AUDIO_BUFFERED_BYTES = 64 * 1024;
const BRIDGE_ERROR_CODES = new Set([
  "bridge_proxy_failed",
  "bridge_connect_failed",
  "bridge_timeout",
  "bridge_closed",
]);

function normalizeBridgeErrorCode(code: unknown): string {
  const normalized = normalizedErrorCode(code);
  return BRIDGE_ERROR_CODES.has(normalized) ? normalized : "bridge_closed";
}

export function offerHasZeroIceCandidates(sdp: string): boolean {
  // 仅对浏览器生成的完整 SDP（以 v=0 开头）判断 0 候选，避免误伤单测占位符。
  return /^v=0(?:\r?\n|$)/.test(sdp) && !/^a=candidate:/m.test(sdp);
}

/**
 * 服务端 WebRTC 桥接的 `/media` WebSocket 客户端封装：
 * - Binary 帧：双向 24kHz 单声道 20ms (960B) PCM16 LE 实时音频
 * - Text 帧：`oai-events` JSON（经 ProviderDataChannel 适配器交给 CodexVoiceProviderChannel）
 * - `cccc.*` 控制帧：本地拦截处理 `cccc.bridge_ready` / `cccc.bridge_error`，不透传给 provider 通道
 */
export class CodexVoiceBridgeMedia {
  private socket: WebSocket | null = null;
  private audio: CodexVoiceBridgeAudio | null = null;
  private stream: MediaStream | null = null;
  private channelState: RTCDataChannelState = "connecting";
  private lowThreshold = 0;
  private backpressureTimer: ReturnType<typeof setInterval> | null = null;
  private readyTimer: ReturnType<typeof setTimeout> | null = null;
  private settleReady: ((errorCode?: string) => void) | null = null;
  private ready = false;
  private captureStarted = false;
  private closed = false;
  private reportedErrorCode: string | null = null;

  readonly channel: ProviderDataChannel;

  constructor(
    private readonly onFailure: (code: string) => void,
    private readonly isStopping: () => boolean,
    private readonly onBlocked: (blocked: boolean) => void,
    private readonly onEnded: (reason: CodexVoiceEndReason) => void = () => {},
  ) {
    this.channel = this.createChannelAdapter();
  }

  private createChannelAdapter(): ProviderDataChannel {
    const channel: ProviderDataChannel = {
      binaryType: "arraybuffer",
      readyState: "connecting",
      bufferedAmount: 0,
      bufferedAmountLowThreshold: 0,
      onopen: null,
      onmessage: null,
      onerror: null,
      onclose: null,
      onbufferedamountlow: null,
      send: (data: string) => this.sendProviderText(data),
      close: () => this.close(),
    };
    Object.defineProperties(channel, {
      readyState: { get: () => this.channelState, enumerable: true },
      bufferedAmount: { get: () => this.socket?.bufferedAmount ?? 0, enumerable: true },
      bufferedAmountLowThreshold: {
        get: () => this.lowThreshold,
        set: (value: number) => {
          this.lowThreshold = Math.max(0, value);
        },
        enumerable: true,
      },
    });
    return channel;
  }

  /** 在用户点击手势期间提前创建 AudioContext，避免异步 await 后被浏览器拦截播放。 */
  prepareAudio(element: HTMLAudioElement): void {
    if (this.audio) return;
    this.audio = new CodexVoiceBridgeAudio(element, (blocked) => {
      if (!this.stopping()) this.onBlocked(blocked);
    });
  }

  /** 连接 `/media` WebSocket 并等待后端发来 `cccc.bridge_ready`。 */
  async connect(generation: string, stream: MediaStream): Promise<void> {
    if (this.stopping()) return;
    this.stream = stream;
    this.channelState = "connecting";
    this.reportedErrorCode = null;

    await new Promise<void>((resolve, reject) => {
      this.settleReady = (errorCode) => {
        this.settleReady = null;
        this.clearReadyTimer();
        if (errorCode) reject(failure(errorCode));
        else resolve();
      };
      this.readyTimer = setTimeout(() => {
        this.finishBeforeReady("bridge_timeout");
      }, BRIDGE_READY_TIMEOUT_MS);

      try {
        const socket = new WebSocket(getCodexVoiceMediaWebSocketUrl(generation));
        socket.binaryType = "arraybuffer";
        this.socket = socket;
        socket.onmessage = (event) => void this.handleMessage(event.data);
        socket.onerror = () => {
          if (this.stopping()) return;
          if (!this.ready) {
            this.finishBeforeReady(this.reportedErrorCode || "bridge_connect_failed");
          } else {
            this.failRuntime(this.reportedErrorCode || "bridge_closed");
          }
        };
        socket.onclose = (event) => {
          this.channelState = "closed";
          this.clearBackpressureTimer();
          if (this.stopping()) return;
          // 通话被别处停止时服务端以 1000 voice_call_ended 关闭，走正常结束而非报错。
          if (this.ready && event?.code === 1000 && event?.reason === "voice_call_ended") {
            this.close();
            this.onEnded("call_stopped");
            return;
          }
          if (!this.ready) {
            this.finishBeforeReady(this.reportedErrorCode || "bridge_connect_failed");
          } else {
            this.failRuntime(this.reportedErrorCode || "bridge_closed");
          }
        };
      } catch {
        this.finishBeforeReady("bridge_connect_failed");
      }
    });
  }

  async resumeAudio(): Promise<boolean> {
    if (this.stopping() || !this.audio) return false;
    return this.audio.resume();
  }

  interruptPlayback(): void {
    this.audio?.interrupt();
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.ready = false;
    this.channelState = "closed";
    this.clearReadyTimer();
    this.clearBackpressureTimer();
    this.settleReady = null;
    const socket = this.socket;
    this.socket = null;
    if (socket) {
      socket.onopen = null;
      socket.onmessage = null;
      socket.onerror = null;
      socket.onclose = null;
      socket.close();
    }
    this.audio?.close();
    this.audio = null;
    this.stream = null;
  }

  private stopping(): boolean {
    return this.closed || this.isStopping();
  }

  private sendProviderText(data: string): void {
    if (
      this.stopping() ||
      !this.ready ||
      !this.socket ||
      this.socket.readyState !== WebSocket.OPEN
    ) {
      throw failure("provider_command_failed");
    }
    this.socket.send(data);
    this.ensureBackpressureWatch();
  }

  private ensureBackpressureWatch(): void {
    const socket = this.socket;
    if (!socket || this.backpressureTimer !== null) return;
    if (socket.bufferedAmount <= this.lowThreshold) return;
    // WebSocket 没有 onbufferedamountlow 事件，通过轻量轮询补齐背压恢复通知，防止发送停住。
    this.backpressureTimer = setInterval(() => {
      if (this.stopping() || !this.socket || this.socket.readyState !== WebSocket.OPEN) {
        this.clearBackpressureTimer();
        return;
      }
      if (this.socket.bufferedAmount <= this.lowThreshold) {
        this.clearBackpressureTimer();
        this.channel.onbufferedamountlow?.(new Event("bufferedamountlow"));
      }
    }, BACKPRESSURE_POLL_MS);
  }

  private async handleMessage(data: unknown): Promise<void> {
    if (this.stopping()) return;
    if (data instanceof ArrayBuffer) {
      if (this.ready) this.audio?.appendPcm16(data);
      return;
    }
    if (typeof Blob !== "undefined" && data instanceof Blob) {
      const buffer = await data.arrayBuffer();
      if (!this.stopping() && this.ready) this.audio?.appendPcm16(buffer);
      return;
    }
    if (typeof data !== "string") return;

    // 拦截后端自己的 cccc.* 控制帧，不透传给 CodexVoiceProviderChannel。
    let parsed: Record<string, unknown> | null = null;
    try {
      parsed = asRecord(JSON.parse(data));
    } catch {
      parsed = null;
    }
    const type = typeof parsed?.type === "string" ? parsed.type : "";
    if (type.startsWith("cccc.")) {
      this.handleControlFrame(type, parsed);
      return;
    }

    if (this.ready) {
      this.channel.onmessage?.({ data });
    }
  }

  private handleControlFrame(type: string, payload: Record<string, unknown> | null): void {
    if (type === "cccc.bridge_ready") {
      if (this.ready || this.stopping()) return;
      this.ready = true;
      this.channelState = "open";
      this.startMicrophoneCapture();
      this.channel.onopen?.(new Event("open"));
      this.settleReady?.();
      return;
    }
    if (type === "cccc.bridge_error") {
      const code = normalizeBridgeErrorCode(payload?.code);
      this.reportedErrorCode = code;
      if (!this.ready) {
        this.finishBeforeReady(code);
      } else {
        this.failRuntime(code);
      }
    }
  }

  private startMicrophoneCapture(): void {
    if (this.captureStarted || !this.audio || !this.stream) return;
    this.captureStarted = true;
    void this.audio
      .startCapture(this.stream, (frame) => {
        const socket = this.socket;
        if (
          this.stopping() ||
          !this.ready ||
          !socket ||
          socket.readyState !== WebSocket.OPEN ||
          frame.byteLength !== PCM_FRAME_BYTES
        ) {
          return;
        }
        // 实时音频发送遇到明显积压时丢弃当前帧，避免声音滞后并防止阻塞文本命令。
        if (socket.bufferedAmount > MAX_AUDIO_BUFFERED_BYTES) return;
        try {
          socket.send(frame);
        } catch {
          this.failRuntime("bridge_closed");
        }
      })
      .catch(() => {
        if (!this.stopping()) this.failRuntime("microphone_failed");
      });
  }

  private finishBeforeReady(code: string): void {
    const settle = this.settleReady;
    this.settleReady = null;
    this.clearReadyTimer();
    this.closeSocketOnly();
    settle?.(code);
  }

  private failRuntime(code: string): void {
    if (this.stopping()) return;
    this.close();
    this.onFailure(code);
  }

  private closeSocketOnly(): void {
    this.channelState = "closed";
    this.clearBackpressureTimer();
    const socket = this.socket;
    this.socket = null;
    if (socket) {
      socket.onopen = null;
      socket.onmessage = null;
      socket.onerror = null;
      socket.onclose = null;
      socket.close();
    }
  }

  private clearReadyTimer(): void {
    if (this.readyTimer !== null) clearTimeout(this.readyTimer);
    this.readyTimer = null;
  }

  private clearBackpressureTimer(): void {
    if (this.backpressureTimer !== null) clearInterval(this.backpressureTimer);
    this.backpressureTimer = null;
  }
}
