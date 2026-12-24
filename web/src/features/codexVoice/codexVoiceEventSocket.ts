import { getCodexVoiceWebSocketUrl, type CodexVoiceCallInfo } from "../../services/api";
import { eventStreamCloseCode, failure, normalizedErrorCode } from "./codexVoiceProtocol";
import type { CodexVoiceEndReason } from "./codexVoiceTypes";

const SERVER_READY_TIMEOUT_MS = 10_000;
const SERVER_HEARTBEAT_INTERVAL_MS = 15_000;

export type CodexVoiceServerMessage = Record<string, unknown>;

export class CodexVoiceEventSocket {
  private socket: WebSocket | null = null;
  private heartbeatTimer: number | null = null;
  private readyTimer: number | null = null;
  private rejectConnect: ((error: Error) => void) | null = null;
  private lastServerErrorCode = "";
  private closed = false;

  constructor(
    private readonly call: CodexVoiceCallInfo,
    private readonly onMessage: (message: CodexVoiceServerMessage) => void,
    private readonly onFailure: (code: string) => void,
    private readonly isStopping: () => boolean,
    private readonly onEnded: (reason: CodexVoiceEndReason) => void,
  ) {}

  connect(): Promise<void> {
    if (this.closed) return Promise.reject(failure("event_stream_setup_closed"));
    const started = performance.now();
    const socket = new WebSocket(getCodexVoiceWebSocketUrl(this.call.generation));
    this.socket = socket;
    return new Promise<void>((resolve, reject) => {
      let ready = false;
      this.rejectConnect = reject;
      const settleReject = (code: string) => {
        const rejectPending = this.rejectConnect;
        this.rejectConnect = null;
        this.clearReadyTimer();
        rejectPending?.(failure(code));
      };
      this.readyTimer = window.setTimeout(() => {
        if (!ready) settleReject("event_stream_timeout");
      }, SERVER_READY_TIMEOUT_MS);
      socket.onmessage = (event) => {
        if (this.closed) return;
        let message: CodexVoiceServerMessage;
        try {
          message = JSON.parse(String(event.data)) as CodexVoiceServerMessage;
        } catch {
          this.onFailure("invalid_server_event");
          return;
        }
        if (message.type === "ready") {
          if (ready || this.closed || this.isStopping()) return;
          ready = true;
          this.rejectConnect = null;
          this.clearReadyTimer();
          this.onMessage(message);
          this.heartbeatTimer = window.setInterval(() => {
            this.send({ type: "heartbeat" });
          }, SERVER_HEARTBEAT_INTERVAL_MS);
          resolve();
          return;
        }
        if (message.type === "error") {
          this.lastServerErrorCode = normalizedErrorCode(message.code) || "unknown";
        } else {
          this.lastServerErrorCode = "";
        }
        this.onMessage(message);
      };
      socket.onerror = () => {
        if (this.closed) return;
        if (!ready) settleReject("event_stream_connect_failed");
      };
      socket.onclose = (event) => {
        this.clearReadyTimer();
        this.clearHeartbeat();
        // 主动 close()（如直连降级拆旧连接）后晚到的 onclose 绝不报失败或触发 onEnded。
        if (this.closed) {
          if (!ready) settleReject("event_stream_setup_closed");
          return;
        }
        if (
          !this.isStopping() &&
          event.code === 1000 &&
          (event.reason === "call_stopped" || event.reason === "server_shutdown")
        ) {
          this.onEnded(event.reason);
          if (!ready) settleReject("event_stream_setup_closed");
          return;
        }
        if (!this.isStopping()) {
          console.warn("Codex Voice control connection ended", {
            generation: this.call.generation,
            ready,
            close_code: event.code,
            was_clean: event.wasClean,
            elapsed_ms: Math.round(performance.now() - started),
            time_unix_ms: Date.now(),
            page_state: globalThis.document?.visibilityState,
          });
        }
        if (!ready) settleReject("event_stream_setup_closed");
        else if (!this.isStopping()) {
          this.onFailure(eventStreamCloseCode(this.lastServerErrorCode));
        }
      };
    });
  }

  send(message: unknown): boolean {
    const socket = this.socket;
    if (this.closed || !socket || socket.readyState !== WebSocket.OPEN) return false;
    try {
      socket.send(JSON.stringify(message));
      return true;
    } catch {
      return false;
    }
  }

  close(): void {
    this.closed = true;
    this.clearReadyTimer();
    this.clearHeartbeat();
    const rejectPending = this.rejectConnect;
    this.rejectConnect = null;
    rejectPending?.(failure("event_stream_setup_closed"));
    const socket = this.socket;
    this.socket = null;
    if (socket) {
      socket.onmessage = null;
      socket.onerror = null;
      socket.onclose = null;
      socket.close(1000, "voice session stopped");
    }
  }

  private clearReadyTimer(): void {
    if (this.readyTimer !== null) window.clearTimeout(this.readyTimer);
    this.readyTimer = null;
  }

  private clearHeartbeat(): void {
    if (this.heartbeatTimer !== null) window.clearInterval(this.heartbeatTimer);
    this.heartbeatTimer = null;
  }
}
