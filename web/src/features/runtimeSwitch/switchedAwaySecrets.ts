import { fetchActorPrivateEnvKeys } from "../../services/api";
import type { ActorRuntimeSwitchTarget } from "../../services/api";
import type { Actor } from "../../types";

/** Names of the member's own secrets that this switch deletes for good. Undefined when they
 * could not be read, so the caller still has to ask. */
export async function secretsDeletedBySwitch(
  groupId: string,
  actor: Actor,
  target: ActorRuntimeSwitchTarget,
): Promise<string[] | undefined> {
  // A native member has none: switching to it already removed them.
  if (actor.external_session_id) return [];
  const leavesProfile = Boolean(actor.profile_id) && !("profile_id" in target && target.profile_id);
  if (target.kind === "managed" && !leavesProfile) return [];
  try {
    const response = await fetchActorPrivateEnvKeys(groupId, actor.id, { dormant: true });
    return response.ok ? response.result.keys : undefined;
  } catch {
    return undefined;
  }
}
