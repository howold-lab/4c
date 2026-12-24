// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ComposerSendControl } from "./ComposerSendControl";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { defaultValue?: string }) => opts?.defaultValue ?? key,
  }),
}));

describe("ComposerSendControl", () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT =
      true;
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
  });

  it("shows monochrome stop button when input is empty and an active turn can be cancelled", async () => {
    const onStop = vi.fn();
    await act(async () => {
      root.render(
        <ComposerSendControl
          onSend={vi.fn()}
          onStopActiveTurn={onStop}
          canStopActiveTurn
          busy={false}
          canSend={false}
          title="Send"
        />,
      );
    });

    const stopBtn = host.querySelector<HTMLButtonElement>("[data-composer-stop-primary]");
    expect(stopBtn).not.toBeNull();
    expect(host.querySelector("[data-composer-send-primary]")).toBeNull();
    await act(async () => stopBtn?.click());
    expect(onStop).toHaveBeenCalledTimes(1);
  });

  it("switches back to send button as soon as user types follow-up text", async () => {
    await act(async () => {
      root.render(
        <ComposerSendControl
          onSend={vi.fn()}
          onStopActiveTurn={vi.fn()}
          canStopActiveTurn
          busy={false}
          canSend
          title="Send"
        />,
      );
    });

    expect(host.querySelector("[data-composer-stop-primary]")).toBeNull();
    expect(host.querySelector("[data-composer-send-primary]")).not.toBeNull();
  });
});
