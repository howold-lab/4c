import type { CodexVoicePhase } from "./codexVoiceTypes";

export class CodexVoicePeerMonitor {
  private peer: RTCPeerConnection | null = null;
  private disconnectTimer: number | null = null;

  bind(args: {
    peer: RTCPeerConnection;
    audio: HTMLAudioElement;
    resumeAudio(): Promise<boolean>;
    onPhase(phase: CodexVoicePhase): void;
    onFailure(code: string): void;
    isStopping(): boolean;
    isStarting(): boolean;
  }): void {
    this.close();
    const { peer, audio, resumeAudio, onPhase, onFailure, isStopping, isStarting } = args;
    this.peer = peer;
    peer.ontrack = (event) => {
      if (this.peer !== peer || isStopping()) return;
      audio.srcObject = event.streams[0] || new MediaStream([event.track]);
      void resumeAudio();
    };
    peer.onconnectionstatechange = () => {
      if (this.peer !== peer || isStopping()) return;
      if (peer.connectionState === "connected") {
        this.clearDisconnectTimer();
        onPhase("listening");
        return;
      }
      // 启动握手阶段由 waitForDataChannelOpen 统一报告 peer_failed / peer_timeout，避免抢跑误报 peer_closed
      if (isStarting()) return;
      if (peer.connectionState === "disconnected") {
        onPhase("connecting");
        this.clearDisconnectTimer();
        this.disconnectTimer = window.setTimeout(() => {
          if (this.peer === peer && peer.connectionState === "disconnected") {
            onFailure("peer_disconnected");
          }
        }, 5_000);
        return;
      }
      if (peer.connectionState === "failed" || peer.connectionState === "closed") {
        onFailure("peer_closed");
      }
    };
  }

  close(): void {
    this.clearDisconnectTimer();
    const peer = this.peer;
    this.peer = null;
    if (peer) {
      peer.ontrack = null;
      peer.onconnectionstatechange = null;
    }
  }

  private clearDisconnectTimer(): void {
    if (this.disconnectTimer !== null) window.clearTimeout(this.disconnectTimer);
    this.disconnectTimer = null;
  }
}
