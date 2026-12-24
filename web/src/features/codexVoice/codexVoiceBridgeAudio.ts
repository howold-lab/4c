import { failure } from "./codexVoiceProtocol";

const SAMPLE_RATE = 24_000;
/** 起播抖动缓冲（40ms = 2 帧），兼顾流畅与低延迟。 */
const INITIAL_BUFFER_SECONDS = 0.04;
/** 软水位（120ms）：连续音频流中大多为静音帧，超过此水位时优先丢弃静音帧吸收时钟漂移。 */
const SOFT_QUEUED_SECONDS = 0.12;
/** 硬水位（1s）：容忍 TCP 代理抖动后的突发语音帧不吞字，仅在真正失控积压时裁剪旧缓冲。 */
const MAX_QUEUED_SECONDS = 1.0;
/** 静音帧峰值阈值（约 -50dBFS），保守判断避免误丢轻声语音。 */
const SILENCE_PEAK_INT16 = 96;

/** 检测当前浏览器环境是否支持 Bridge 实时音频所需的 AudioContext 与 AudioWorkletNode。 */
export function bridgeAudioSupported(): boolean {
  return typeof AudioContext !== "undefined" && typeof AudioWorkletNode !== "undefined";
}

/**
 * Codex Bridge 模式专用的低延迟实时 PCM16 (24kHz 单声道) 采集与播放模块。
 * 与按 responseId 长队列排队的 GrokVoiceAudio 不同，这里严格限制播放积压，
 * 避免长通话延迟越积越长或打断后继续播旧声音。
 */
export class CodexVoiceBridgeAudio {
  private readonly context: AudioContext;
  private readonly destination: MediaStreamAudioDestinationNode;
  private capture: AudioWorkletNode | null = null;
  private source: MediaStreamAudioSourceNode | null = null;
  private readonly nodes = new Set<AudioBufferSourceNode>();
  private nextPlaybackTime = 0;
  private closed = false;
  private readonly ready: Promise<void>;

  constructor(
    private readonly audio: HTMLAudioElement,
    private readonly onBlocked: (blocked: boolean) => void,
  ) {
    if (typeof AudioContext === "undefined" || typeof AudioWorkletNode === "undefined") {
      throw failure("audio_worklet_unsupported");
    }
    this.context = new AudioContext();
    this.destination = this.context.createMediaStreamDestination();
    audio.srcObject = this.destination.stream;
    // 在用户点击手势期间尽早解锁音频上下文。
    void this.resume();
    this.ready = this.context.audioWorklet.addModule(
      new URL("./grokVoiceCapture.worklet.js", import.meta.url).href,
    );
    void this.ready.catch(() => undefined);
  }

  /** 启动 20ms (960B, 24kHz 单声道 PCM16 LE) 麦克风采集。 */
  async startCapture(stream: MediaStream, onFrame: (buffer: ArrayBuffer) => void): Promise<void> {
    await this.ready;
    if (this.closed) return;
    this.source = this.context.createMediaStreamSource(stream);
    this.capture = new AudioWorkletNode(this.context, "cccc-grok-voice-capture", {
      channelCount: 1,
      channelCountMode: "explicit",
      outputChannelCount: [1],
    });
    this.capture.port.onmessage = (event: MessageEvent<unknown>) => {
      if (!this.closed && event.data instanceof ArrayBuffer) onFrame(event.data);
    };
    this.source.connect(this.capture);
    // Worklet 节点输出静音，挂到 destination 以维持 AudioWorklet 渲染驱动。
    this.capture.connect(this.context.destination);
  }

  /** 追加一帧 24kHz 单声道 PCM16 小端音频并调度低延迟播放。 */
  appendPcm16(frame: ArrayBuffer): void {
    if (this.closed || frame.byteLength < 2) return;
    const sampleCount = Math.floor(frame.byteLength / 2);
    if (sampleCount === 0) return;

    const view = new DataView(frame, 0, sampleCount * 2);
    const now = this.context.currentTime;
    const queued = this.nextPlaybackTime - now;
    if (queued > SOFT_QUEUED_SECONDS && this.isSilent(view, sampleCount)) {
      // 超过软水位时直接丢弃静音帧，无感吸收连续流时钟漂移而不打断人声。
      return;
    }
    if (queued > MAX_QUEUED_SECONDS) {
      // 实时流积压超过硬水位时立刻清空陈旧待播片段，从最新帧重新低延迟接续。
      this.interrupt();
    }

    const start =
      this.nextPlaybackTime > now ? this.nextPlaybackTime : now + INITIAL_BUFFER_SECONDS;
    const buffer = this.context.createBuffer(1, sampleCount, SAMPLE_RATE);
    const channel = buffer.getChannelData(0);
    for (let i = 0; i < sampleCount; i++) {
      channel[i] = view.getInt16(i * 2, true) / 32768;
    }

    const node = this.context.createBufferSource();
    node.buffer = buffer;
    node.connect(this.destination);
    this.nodes.add(node);
    node.onended = () => {
      if (!this.nodes.delete(node) || this.closed) return;
      node.disconnect();
    };
    node.start(start);
    this.nextPlaybackTime = start + buffer.duration;
  }

  private isSilent(view: DataView, sampleCount: number): boolean {
    for (let i = 0; i < sampleCount; i++) {
      const sample = view.getInt16(i * 2, true);
      if (sample > SILENCE_PEAK_INT16 || sample < -SILENCE_PEAK_INT16) return false;
    }
    return true;
  }

  /** 立即停止并清空本地已排队的待播音频（用于打断或超限裁剪）。 */
  interrupt(): void {
    const active = [...this.nodes];
    this.nodes.clear();
    this.nextPlaybackTime = 0;
    for (const node of active) {
      node.onended = null;
      try {
        node.stop();
      } catch {
        /* 节点已自然结束。 */
      }
      node.disconnect();
    }
  }

  async resume(): Promise<boolean> {
    if (this.closed) return false;
    try {
      await this.context.resume();
      if (this.closed) return false;
      await this.audio.play();
      if (this.closed) return false;
      this.onBlocked(false);
      return true;
    } catch {
      if (!this.closed) {
        this.onBlocked(true);
        await this.context.suspend().catch(() => undefined);
      }
      return false;
    }
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.interrupt();
    if (this.capture) this.capture.port.onmessage = null;
    this.capture?.disconnect();
    this.source?.disconnect();
    for (const track of this.destination.stream.getTracks()) track.stop();
    this.audio.pause();
    this.audio.srcObject = null;
    void this.context.close().catch(() => undefined);
  }
}
