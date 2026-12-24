import { useCallback } from "react";
import { getChatSession, useUIStore } from "../stores/useUIStore";
import { useModalStore } from "../stores/useModalStore";

/** What fills the right-hand column; `resources` is the resource panel docked there. */
export type SidePanelSurface = "files" | "presentation" | "resources" | "tasks";

/**
 * One right-hand column, multiple surfaces (files / tasks / presentation / resources).
 *
 * The Group work controls select the column; keep switching and viewer cleanup together.
 */
export function useSidePanelSelection(groupId: string) {
  const filesPanelOpen = useUIStore((state) =>
    groupId ? getChatSession(groupId, state.chatSessions).filesPanelOpen : false,
  );
  const tasksPanelOpen = useUIStore((state) =>
    groupId ? getChatSession(groupId, state.chatSessions).tasksPanelOpen : false,
  );
  const presentationDockOpen = useUIStore((state) =>
    groupId ? getChatSession(groupId, state.chatSessions).presentationDockOpen : false,
  );
  const setChatFilesPanelOpen = useUIStore((state) => state.setChatFilesPanelOpen);
  const setChatTasksPanelOpen = useUIStore((state) => state.setChatTasksPanelOpen);
  const setChatPresentationDockOpen = useUIStore((state) => state.setChatPresentationDockOpen);
  const presentationViewer = useModalStore((state) => state.presentationViewer);
  const setPresentationViewer = useModalStore((state) => state.setPresentationViewer);

  const activeSidePanel: SidePanelSurface | null = !groupId
    ? null
    : filesPanelOpen
      ? "files"
      : tasksPanelOpen
        ? "tasks"
        : presentationDockOpen
          ? "presentation"
          : null;

  /** Selecting the active surface collapses the column; selecting another swaps it. */
  const selectSidePanel = useCallback(
    (surface: SidePanelSurface) => {
      if (!groupId) return;
      const next = activeSidePanel === surface ? null : surface;
      setChatFilesPanelOpen(groupId, next === "files");
      setChatTasksPanelOpen(groupId, next === "tasks");
      setChatPresentationDockOpen(groupId, next === "presentation");
      // A slot viewer belongs to the presentation surface; anything else releases it.
      if (
        next !== "presentation" &&
        presentationViewer?.groupId === groupId &&
        presentationViewer.surface === "split"
      ) {
        setPresentationViewer(null);
      }
    },
    [
      activeSidePanel,
      groupId,
      presentationViewer,
      setChatFilesPanelOpen,
      setChatTasksPanelOpen,
      setChatPresentationDockOpen,
      setPresentationViewer,
    ],
  );

  return { activeSidePanel, selectSidePanel };
}
