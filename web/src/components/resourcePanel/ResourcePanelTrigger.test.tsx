// @vitest-environment happy-dom

import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { useResourcePanelStore } from "../../stores/useResourcePanelStore";
import { ResourcePanelTrigger } from "./ResourcePanelTrigger";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

describe("ResourcePanelTrigger", () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    useResourcePanelStore.setState({ groups: {} });
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
  });

  it("hides when there are no open tabs and the panel is closed", async () => {
    await act(async () =>
      root.render(<ResourcePanelTrigger groupId="g1" shown={false} onToggle={() => {}} />),
    );
    expect(host.querySelector("[data-resource-panel-toggle]")).toBeNull();
  });

  it("appears when a tab is open or the panel is shown", async () => {
    const onToggle = vi.fn();
    await act(async () => {
      useResourcePanelStore
        .getState()
        .open(
          "g1",
          { kind: "workspace", scopeKey: "s1", scopeUrl: "/repo", path: "src/app.ts" },
          "app.ts",
        );
      root.render(<ResourcePanelTrigger groupId="g1" shown={false} onToggle={onToggle} />);
    });
    const button = host.querySelector<HTMLButtonElement>("[data-resource-panel-toggle]");
    expect(button).not.toBeNull();
    expect(button?.textContent).toContain("1");
    await act(async () => button?.click());
    expect(onToggle).toHaveBeenCalledTimes(1);
  });
});
