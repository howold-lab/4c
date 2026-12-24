import { useTranslation } from "react-i18next";
import { useGroupStore } from "../../stores";
import type { LedgerEvent } from "../../types";

/**
 * Marks a message in a shared Group that was revoked (CCCC_SHARED_GROUP_V1 §15):
 * its author was removed before the owner received it, so no other member
 * sees it. On the author's own replica it reads as not delivered.
 */
export function SharedRevokedMark({ groupId, event }: { groupId: string; event: LedgerEvent }) {
  const { t } = useTranslation("layout");
  const shared = useGroupStore(
    (state) => state.groups.find((group) => group.group_id === groupId)?.shared,
  );
  const sg = (
    event.data as { sg?: { author?: unknown; seq?: unknown; wire_group?: string } } | undefined
  )?.sg;
  // Handles and sequence numbers can recur in a later sharing session.
  if (sg?.wire_group !== shared?.wire_group) return null;
  const author = typeof sg?.author === "string" ? sg.author : "";
  const seq = typeof sg?.seq === "number" ? sg.seq : 0;
  const finalSeq = author ? shared?.revoked?.[author] : undefined;
  if (finalSeq === undefined || seq <= finalSeq) return null;
  return (
    <span role="status" className="text-xs text-[var(--color-text-muted)]">
      {t(author === shared?.handle ? "shared.notDelivered" : "shared.revokedMessage")}
    </span>
  );
}
