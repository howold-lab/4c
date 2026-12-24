// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";

import { ChetComposer } from "./ChetComposer";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

const render = (onSend: () => void) =>
  act(async () =>
    root.render(
      <ChetComposer
        draft="Draft"
        storageAvailable={true}
        problem={null}
        duplicateRisk={false}
        onText={() => undefined}
        onSend={onSend}
        onDismissProblem={() => undefined}
        onReviewRecovery={() => undefined}
      />,
    ),
  );

const press = (init: KeyboardEventInit) =>
  act(async () => {
    host
      .querySelector("textarea")!
      .dispatchEvent(
        new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...init }),
      );
  });

it("sends on bare Enter and Ctrl/Cmd+Enter, while Shift+Enter and Alt+Enter keep a new line", async () => {
  const onSend = vi.fn();
  await render(onSend);
  await press({ shiftKey: true });
  await press({ altKey: true });
  expect(onSend).not.toHaveBeenCalled();
  await press({});
  await press({ ctrlKey: true });
  await press({ metaKey: true });
  expect(onSend).toHaveBeenCalledTimes(3);
});

it("shows the Enter-to-send hint in the textarea title", async () => {
  await render(vi.fn());
  expect(host.querySelector("textarea")!.title).toBe("chat:sendKeyEnter");
});
