import { afterEach, expect, it } from "vite-plus/test";
import { useModalStore } from "../stores/useModalStore";
import { dismissAppModals, shouldMountAppModals } from "./appLazyMount";

afterEach(() => {
  useModalStore.setState(useModalStore.getInitialState(), true);
});

it("dismisses every modal key (including search) and overlay trigger so shouldMountAppModals becomes false", () => {
  const modalKeys = Object.keys(useModalStore.getState().modals) as Array<
    keyof ReturnType<typeof useModalStore.getState>["modals"]
  >;
  expect(modalKeys).toContain("search");

  for (const key of modalKeys) {
    useModalStore.getState().openModal(key);
    expect(shouldMountAppModals(useModalStore.getState())).toBe(true);
    dismissAppModals(useModalStore.getState());
    expect(shouldMountAppModals(useModalStore.getState())).toBe(false);
  }

  useModalStore.getState().setRecipientsModal("ev_1");
  expect(shouldMountAppModals(useModalStore.getState())).toBe(true);
  dismissAppModals(useModalStore.getState());
  expect(shouldMountAppModals(useModalStore.getState())).toBe(false);

  useModalStore.setState({
    presentationViewer: { groupId: "g1", slotId: "s1", surface: "modal" },
    presentationPin: { groupId: "g1", slotId: "s1" },
    editingActor: { id: "a1" } as never,
  });
  expect(shouldMountAppModals(useModalStore.getState())).toBe(true);
  dismissAppModals(useModalStore.getState());
  expect(shouldMountAppModals(useModalStore.getState())).toBe(false);
});
