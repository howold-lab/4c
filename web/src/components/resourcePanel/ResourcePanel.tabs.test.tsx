// @vitest-environment happy-dom

import { act, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { useResourcePanelStore } from "../../stores/useResourcePanelStore";
import { ResourcePanel } from "./ResourcePanel";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n: { language: "en", resolvedLanguage: "en" },
  }),
}));
vi.mock("./ResourceTabBody", () => ({ ResourceTabBody: () => <div data-testid="tab-body" /> }));
vi.mock("./ResourceTabsList", () => ({ ResourceTabsList: () => <div data-testid="tabs-list" /> }));
vi.mock("./ResourceTabMenu", () => ({ ResourceTabMenu: () => null }));
vi.mock("./useFrontWorkspaceLoad", () => ({ useFrontWorkspaceLoad: () => {} }));

describe("ResourcePanel single-tab shrink behavior", () => {
  let host: HTMLDivElement;
  let slot: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    useResourcePanelStore.setState({ groups: {} });
    host = document.createElement("div");
    slot = document.createElement("div");
    document.body.append(host, slot);
    root = createRoot(host);
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    slot.remove();
  });

  it("allows a lone tab to shrink inside narrow desktop panels so its close button stays visible", async () => {
    useResourcePanelStore
      .getState()
      .open(
        "g1",
        { kind: "presentation", slotId: "slot-1", slotIndex: 1, refKey: "live" },
        "Release Checklist",
      );

    const files = {
      scopes: [],
      selectedScopeKey: "s1",
      selectedScopeUrl: "/repo",
      activePath: "",
      viewer: { path: "", content: "", loading: false, error: "" },
      editor: { dirty: false, saving: false, discard: vi.fn(), save: vi.fn() },
      getFileEditStatus: () => ({ dirty: false, saving: false }),
      getFileDraft: () => undefined,
      navigation: null,
      openFile: vi.fn(),
      loadFile: vi.fn(),
      closeViewer: vi.fn(),
      refreshFiles: vi.fn(),
    } as never;

    const container = createRef<HTMLDivElement>();

    await act(async () => {
      root.render(
        <ResourcePanel
          groupId="g1"
          dock="right"
          layout="docked"
          visible
          slot={slot}
          container={container}
          files={files}
          isDark
          readOnly={false}
          onLocateMessage={() => {}}
          onAttachPath={() => {}}
        />,
      );
    });

    const singleTabWrapper =
      document.querySelector<HTMLElement>("[data-resource-tab]")?.parentElement;
    expect(singleTabWrapper).toBeTruthy();
    expect(singleTabWrapper!.className).toContain("min-w-0");
    expect(singleTabWrapper!.className).not.toContain("shrink-0");

    await act(async () => {
      useResourcePanelStore
        .getState()
        .open(
          "g1",
          { kind: "workspace", scopeKey: "s1", scopeUrl: "/repo", path: "README.md" },
          "README.md",
        );
    });

    const multiTabWrapper =
      document.querySelector<HTMLElement>("[data-resource-tab]")?.parentElement;
    expect(multiTabWrapper!.className).toContain("shrink-0");
    expect(multiTabWrapper!.className).toContain("min-w-[7.5rem]");
  });
});
