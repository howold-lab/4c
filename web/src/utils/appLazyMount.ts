export function shouldMountAppModals(input: {
  modals?: Record<string, boolean>;
  recipientsEventId?: string | null;
  presentationViewer?: unknown | null;
  presentationPin?: unknown | null;
  editingActor?: unknown | null;
}): boolean {
  if (input.editingActor || input.presentationViewer || input.presentationPin) return true;
  if (String(input.recipientsEventId || "").trim()) return true;
  return Object.values(input.modals || {}).some((value) => Boolean(value));
}

/** 关闭所有会触发 AppModals 挂载的弹窗状态，确保出错边界点「关闭」后一定能回到下层页面。 */
export function dismissAppModals<K extends string>(store: {
  modals: Record<K, boolean>;
  closeModal: (name: K) => void;
  setRecipientsModal: (eventId: string | null) => void;
  setPresentationViewer: (viewer: null) => void;
  setPresentationPin: (pin: null) => void;
  setEditingActor: (actor: null) => void;
}): void {
  for (const key of Object.keys(store.modals) as K[]) {
    if (store.modals[key]) store.closeModal(key);
  }
  store.setRecipientsModal(null);
  store.setPresentationViewer(null);
  store.setPresentationPin(null);
  store.setEditingActor(null);
}
