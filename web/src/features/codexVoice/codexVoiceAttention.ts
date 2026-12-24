import type { CodexVoiceAnalystInfo } from "../../services/api/codexVoice";

/**
 * True when the background session disconnected and will reconnect automatically on the
 * next prompt or start, requiring no user action. Only plain disconnects without a task
 * failure (last_error) or pending permissions qualify.
 */
export function isAutoRecoveringAnalystDisconnect(
  analyst: CodexVoiceAnalystInfo | null | undefined,
): boolean {
  return Boolean(
    analyst &&
    analyst.phase === "needs_attention" &&
    analyst.warning === "analyst_disconnected" &&
    !analyst.last_error?.trim() &&
    !(analyst.permissions?.length ?? 0),
  );
}
