import { useCallback, useEffect, useMemo } from "react";
import { useTranslation } from "react-i18next";
import type { GroupMeta } from "../../types";
import { FolderIcon, PinIcon, PlusIcon } from "../Icons";
import { useUIStore } from "../../stores/useUIStore";
import {
  ensureSidebarSectionsLoaded,
  sectionOf,
  useSidebarSectionsStore,
} from "../../stores/useSidebarSectionsStore";
import { splitIntoSections } from "./sidebarSectionsModel";
import type { GroupMenuActionItem } from "./useGroupMenu";

export function useSidebarSectionsController({
  workingGroups,
  archivedSet,
  canManageSections,
}: {
  workingGroups: GroupMeta[];
  archivedSet: Set<string>;
  canManageSections: boolean;
}) {
  const { t } = useTranslation("layout");
  const sectionLayout = useSidebarSectionsStore((state) => state.layout);
  const showError = useUIStore((state) => state.showError);

  useEffect(() => {
    ensureSidebarSectionsLoaded();
  }, []);

  const split = useMemo(
    () => splitIntoSections(workingGroups, sectionLayout),
    [sectionLayout, workingGroups],
  );

  const saveOrWarn = useCallback(
    (result: Promise<boolean>) => {
      void result.then((ok) => {
        if (!ok) showError(t("sections.saveFailed"));
      });
    },
    [showError, t],
  );

  const sectionActionsFor = useCallback(
    (gid: string): GroupMenuActionItem[] => {
      const trimmed = gid.trim();
      if (!canManageSections || !trimmed || archivedSet.has(trimmed)) return [];
      const store = useSidebarSectionsStore.getState();
      const current = sectionOf(sectionLayout, trimmed);
      const pinned = sectionLayout.pinned.includes(trimmed);
      const moves: GroupMenuActionItem[] = sectionLayout.sections
        .filter((section) => section.id !== current?.id)
        .map((section) => ({
          label: t("sections.moveTo", { name: section.name }),
          icon: <FolderIcon size={15} />,
          section: "sections",
          onClick: () => saveOrWarn(store.moveGroup(trimmed, section.id)),
        }));
      const out: GroupMenuActionItem[] = [...moves];
      if (current) {
        out.push({
          label: t("sections.removeFrom"),
          section: "sections",
          onClick: () => saveOrWarn(store.moveGroup(trimmed, null)),
        });
      }
      out.push({
        label: t("sections.newSection"),
        icon: <PlusIcon size={15} />,
        section: "sections",
        onClick: () => {
          const name = window.prompt(t("sections.newSectionPrompt"));
          if (name?.trim()) saveOrWarn(store.createSection(name, trimmed));
        },
      });
      out.push({
        label: pinned ? t("sections.unpin") : t("sections.pin"),
        icon: <PinIcon size={15} />,
        section: "sections",
        onClick: () => saveOrWarn(store.setPinned(trimmed, !pinned)),
      });
      return out;
    },
    [archivedSet, canManageSections, saveOrWarn, sectionLayout, t],
  );

  return { split, saveOrWarn, sectionActionsFor };
}
