import { failure } from "./codexVoiceProtocol";

const ICE_TIMEOUT_MS = 12_000;
const PEER_READY_TIMEOUT_MS = 15_000;

export function microphoneNeedsSecureContext(): boolean {
  return typeof window !== "undefined" && window.isSecureContext === false;
}

export async function captureMicrophone(inputDeviceId: string): Promise<MediaStream> {
  const audio: MediaTrackConstraints = {
    channelCount: { ideal: 1 },
    echoCancellation: { ideal: true },
    noiseSuppression: { ideal: true },
    autoGainControl: { ideal: true },
  };
  if (inputDeviceId) audio.deviceId = { exact: inputDeviceId };
  try {
    return await navigator.mediaDevices.getUserMedia({ audio });
  } catch (error) {
    if (isUnavailableAudioDevice(error)) throw failure("microphone_unavailable");
    if (error instanceof DOMException && error.name === "NotAllowedError") {
      throw failure("microphone_permission_denied");
    }
    throw failure("microphone_failed");
  }
}

export async function applyOutputDevice(
  audio: HTMLAudioElement,
  outputDeviceId: string,
): Promise<void> {
  const selectable = audio as HTMLAudioElement & {
    setSinkId?: (deviceId: string) => Promise<void>;
  };
  if (typeof selectable.setSinkId !== "function") return;
  try {
    await selectable.setSinkId(outputDeviceId);
  } catch {
    throw failure("speaker_unavailable");
  }
}

export function waitForIceGathering(
  peer: RTCPeerConnection,
  timeoutMs = ICE_TIMEOUT_MS,
): Promise<void> {
  if (peer.iceGatheringState === "complete") return Promise.resolve();
  return new Promise<void>((resolve, reject) => {
    const timeout = window.setTimeout(() => {
      peer.removeEventListener("icegatheringstatechange", onChange);
      reject(failure("ice_timeout"));
    }, timeoutMs);
    const onChange = () => {
      if (peer.iceGatheringState !== "complete") return;
      window.clearTimeout(timeout);
      peer.removeEventListener("icegatheringstatechange", onChange);
      resolve();
    };
    peer.addEventListener("icegatheringstatechange", onChange);
  });
}

export function waitForDataChannelOpen(
  peer: RTCPeerConnection,
  channelState: () => RTCDataChannelState | "closed",
  timeoutMs = PEER_READY_TIMEOUT_MS,
): Promise<void> {
  if (channelState() === "open") return Promise.resolve();
  if (peer.connectionState === "failed" || peer.connectionState === "closed") {
    return Promise.reject(failure("peer_failed"));
  }
  return new Promise<void>((resolve, reject) => {
    let settled = false;
    let poll: number | null = null;
    const cleanup = () => {
      if (poll !== null) window.clearInterval(poll);
      window.clearTimeout(timeout);
      peer.removeEventListener?.("connectionstatechange", check);
    };
    const check = () => {
      if (settled) return;
      if (channelState() === "open") {
        settled = true;
        cleanup();
        resolve();
        return;
      }
      if (peer.connectionState === "failed" || peer.connectionState === "closed") {
        settled = true;
        cleanup();
        reject(failure("peer_failed"));
      }
    };
    const timeout = window.setTimeout(() => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(failure("peer_timeout"));
    }, timeoutMs);
    peer.addEventListener?.("connectionstatechange", check);
    poll = window.setInterval(check, 50);
  });
}

export function createClientSessionId(): string {
  if (typeof crypto.randomUUID === "function") return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function isUnavailableAudioDevice(error: unknown): boolean {
  const name = error instanceof DOMException ? error.name : "";
  return name === "NotFoundError" || name === "OverconstrainedError";
}
