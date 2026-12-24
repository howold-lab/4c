import { expect, it, vi } from "vite-plus/test";
import { createPendingReplyStore, hasUnsentReplyDraft, replyKey } from "./store";

it("holds automatic reloads only for actual input or a pending submission", () => {
  const store = createPendingReplyStore();
  const key = replyKey("a", "r");
  const held = () => hasUnsentReplyDraft(store.getState().entries);
  const draft = { selection: null, text: "" };
  store
    .getState()
    .setDraft(key, {
      ...draft,
      selection: { kind: "other" },
      noteOpen: true,
      text: " \u0085",
      note: "\u0085",
      files: [],
    });
  expect(held()).toBe(false);
  store.getState().setDraft(key, { ...draft, text: "\uFEFF" });
  expect(held()).toBe(true);
  store.getState().setDraft(key, { ...draft, selection: { kind: "option", id: "A" } });
  expect(held()).toBe(true);
  store.getState().setDraft(key, { ...draft, note: "remember me" });
  expect(held()).toBe(true);
  store.getState().setDraft(key, { ...draft, files: [new File(["test"], "pending.txt")] });
  expect(held()).toBe(true);
  store.getState().setDraft(key, draft);
  expect(held()).toBe(false);
  store.getState().begin(key, { v: 1, text: "sending" }, [], () => "attempt");
  expect(held()).toBe(true);
  store.getState().fail(key, "attempt", "NETWORK_ERROR", true);
  expect(held()).toBe(true);
  store.getState().complete(key, "attempt");
  expect(held()).toBe(false);
  const other = replyKey("b", "r");
  store.getState().setDraft(other, { ...draft, text: "keep while waiting" });
  expect(held()).toBe(true);
  const token = store.getState().beginClose(other)!;
  expect(held()).toBe(true);
  store.getState().completeClose(other, token);
  expect(held()).toBe(false);
});

it("keeps unsent drafts separate by Group and request", () => {
  const store = createPendingReplyStore();
  const first = replyKey("a::b", "c");
  const second = replyKey("a", "b::c");
  expect(first).not.toBe(second);
  store.getState().setDraft(first, { selection: { kind: "other" }, text: "未发送" });
  expect(store.getState().entries[first].draft.text).toBe("未发送");
  expect(store.getState().entries[second]).toBeUndefined();
  store.getState().clear(first);
  expect(store.getState().entries[first]).toBeUndefined();
});

it("retries an uncertain answer with the identical client ID and preserves the draft", () => {
  const store = createPendingReplyStore();
  const key = replyKey("group", "request");
  const newId = vi.fn(() => "first-attempt");
  const answer = { v: 1 as const, text: "  response\n" };
  store.getState().setDraft(key, { selection: { kind: "other" }, text: answer.text });
  expect(store.getState().begin(key, answer, [], newId)?.clientId).toBe("first-attempt");
  expect(store.getState().begin(key, answer, [], newId)).toBeNull();
  store.getState().fail(key, "first-attempt", "NETWORK_ERROR", true);
  store.getState().setDraft(key, { selection: { kind: "other" }, text: "different" });
  store.getState().clear(key);
  expect(store.getState().entries[key].draft.text).toBe(answer.text);
  expect(store.getState().begin(key, { v: 1, text: "different" }, [], newId)).toBeNull();
  expect(store.getState().begin(key, answer, [], newId)?.clientId).toBe("first-attempt");
  expect(newId).toHaveBeenCalledOnce();
  store.getState().complete(key, "some-other-id");
  expect(store.getState().entries[key]).toBeDefined();
  store.getState().complete(key, "first-attempt");
  expect(store.getState().entries[key]).toMatchObject({ closed: "answered", attempt: null });
  expect(store.getState().begin(key, answer, [], newId)).toBeNull();
});
