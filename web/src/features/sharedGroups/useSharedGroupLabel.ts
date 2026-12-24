import { useTranslation } from "react-i18next";
import type { GroupMeta } from "../../types";

/** The row and its badge share one accessible name, including read-only history. */
export function useSharedGroupLabel(group: GroupMeta) {
  const { t } = useTranslation("layout");
  const shared = group.shared;
  const readOnlyLabel = shared?.read_only ? t("shared.readOnly") : "";
  const ownerName = shared?.owner_name?.trim() || "";
  const ownership = !shared
    ? ""
    : shared.owner
      ? t("shared.badgeOwner")
      : ownerName
        ? t("shared.badgeMember", { name: ownerName })
        : t("shared.badge");
  return { sharedLabel: [ownership, readOnlyLabel].filter(Boolean).join(" · "), readOnlyLabel };
}
