// @vitest-environment happy-dom
import { act, useRef, type Dispatch, type SetStateAction } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import { createComposerAgentMentionToken } from "../../hooks/composerGroupMentions";
import { useComposerStore } from "../../stores/useComposerStore";
import { useComposerMentionInput } from "./useComposerMentionInput";

const noop = () => {};
let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;

function setter<T>(read: () => T, write: (value: T) => void): Dispatch<SetStateAction<T>> {
  return (value) => write(typeof value === "function" ? (value as (old: T) => T)(read()) : value);
}

function Fixture() {
  const text = useComposerStore((state) => state.composerText);
  const input = useRef<HTMLTextAreaElement>(null);
  const api = useComposerMentionInput({
    text,
    composerRef: input,
    setText: setter(
      () => useComposerStore.getState().composerText,
      (value) => useComposerStore.getState().setComposerText(value),
    ),
    setGroupTokens: setter(
      () => useComposerStore.getState().composerGroupMentionTokens,
      (value) => useComposerStore.getState().setComposerGroupMentionTokens(value),
    ),
    setAgentTokens: setter(
      () => useComposerStore.getState().composerAgentMentionTokens,
      (value) => useComposerStore.getState().setComposerAgentMentionTokens(value),
    ),
    setShowMenu: noop,
    setFilter: noop,
    setKind: noop,
    setActorScope: noop,
    setTargetGroupId: noop,
    updateMenuPosition: noop,
  });
  return (
    <textarea
      ref={input}
      value={text}
      onSelect={(event) => api.rememberSelection(event.currentTarget)}
      onChange={(event) =>
        api.updateText(
          event.target.value,
          event.target.selectionStart,
          event.target.selectionEnd,
          (event.nativeEvent as InputEvent).inputType,
        )
      }
    />
  );
}

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  useComposerStore.setState({
    composerText: "",
    composerGroupMentionTokens: [],
    composerAgentMentionTokens: [],
  });
});

afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.restoreAllMocks();
});

async function prepare(text: string, start: number, end = start) {
  useComposerStore.setState({ composerText: text });
  await act(async () => root.render(<Fixture />));
  const input = host.querySelector("textarea")!;
  input.focus();
  input.setSelectionRange(start, end);
  await act(async () => {
    input.dispatchEvent(new Event("select", { bubbles: true }));
  });
  return input;
}

it("rebases surviving mentions when Undo restores a selected replacement or deletion, then Redo", async () => {
  const agent = createComposerAgentMentionToken({
    actorId: "worker",
    token: "@worker",
    start: 8,
    scope: "selected",
  })!;
  useComposerStore.setState({ composerAgentMentionTokens: [agent] });
  const input = await prepare("REPLACE @worker end", 7);
  const history = async (value: string, start: number, end: number, inputType: string) => {
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(
        input,
        value,
      );
      input.setSelectionRange(start, end);
      input.dispatchEvent(new InputEvent("input", { bubbles: true, inputType }));
    });
  };
  await history("before @worker end", 0, 6, "historyUndo");
  expect(useComposerStore.getState().composerAgentMentionTokens).toEqual([
    { ...agent, start: 7, end: 14 },
  ]);
  await history("REPLACE @worker end", 7, 7, "historyRedo");
  expect(useComposerStore.getState().composerAgentMentionTokens).toEqual([agent]);

  // Undo a deletion: the browser selects the restored text before the mention.
  await act(async () => {
    useComposerStore.setState({
      composerText: " @worker end",
      composerAgentMentionTokens: [{ ...agent, start: 1, end: 8 }],
    });
  });
  await prepare(" @worker end", 0);
  await history("before @worker end", 0, 6, "historyUndo");
  expect(useComposerStore.getState().composerAgentMentionTokens).toEqual([
    { ...agent, start: 7, end: 14 },
  ]);
});
