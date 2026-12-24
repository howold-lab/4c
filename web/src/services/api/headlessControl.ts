import { apiJson } from "./base";
import type { AcpPermission } from "./codexVoice";

export type HeadlessControlState = {
  generation: string;
  permissions: AcpPermission[];
  working: boolean;
};

function headlessControlUrl(groupId: string, actorId: string): string {
  return `/api/v1/groups/${encodeURIComponent(groupId)}/actors/${encodeURIComponent(actorId)}/headless/control`;
}

export async function fetchHeadlessControlState(
  groupId: string,
  actorId: string,
  signal?: AbortSignal,
) {
  return apiJson<{ state: HeadlessControlState | null }>(headlessControlUrl(groupId, actorId), {
    signal,
  });
}

export async function sendHeadlessControl(
  groupId: string,
  actorId: string,
  generation: string,
  command:
    | { action: "cancel" }
    | { action: "permission"; request_id: string; allow: boolean }
    | { action: "interaction"; request_id: string; response: unknown },
) {
  return apiJson<{ cancelled?: boolean; responded?: boolean }>(
    headlessControlUrl(groupId, actorId),
    {
      method: "POST",
      body: JSON.stringify({ ...command, generation }),
    },
  );
}

/**
 * Fetches the actor's live control generation and cancels its active structured turn.
 * Returns `{ ok: true, cancelled }` when the request succeeded.
 */
export async function cancelHeadlessTurn(
  groupId: string,
  actorId: string,
): Promise<{ ok: true; cancelled: boolean } | { ok: false; message: string }> {
  const stateResp = await fetchHeadlessControlState(groupId, actorId);
  if (!stateResp.ok) {
    return { ok: false, message: stateResp.error.message };
  }
  const generation = String(stateResp.result.state?.generation || "").trim();
  if (!generation) {
    return { ok: true, cancelled: false };
  }
  const cancelResp = await sendHeadlessControl(groupId, actorId, generation, { action: "cancel" });
  if (!cancelResp.ok) {
    return { ok: false, message: cancelResp.error.message };
  }
  return { ok: true, cancelled: Boolean(cancelResp.result.cancelled) };
}
