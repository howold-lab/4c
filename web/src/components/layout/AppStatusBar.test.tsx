// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { AppStatusBar } from "./AppStatusBar";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string) => key,
    i18n: { language: "en", resolvedLanguage: "en" },
  }),
}));
vi.mock("../../features/hostStatus/HostStatusLine", () => ({
  HostStatusLine: ({ enabled, variant }: { enabled: boolean; variant?: string }) =>
    enabled ? <div data-host-status-mock data-variant={variant} /> : null,
}));

describe("AppStatusBar", () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
  });

  afterEach(() => {
    act(() => root.unmount());
    host.remove();
  });

  it("在桌面细底栏中横向挂载主机状态、群名与运行中 Agent 计数", () => {
    act(() =>
      root.render(
        <AppStatusBar
          hostStatusEnabled
          sseStatus="connected"
          groupTitle="cccc"
          runningActorCount={3}
          totalActorCount={4}
        />,
      ),
    );
    const bar = host.querySelector("[data-app-status-bar]")!;
    expect(bar).not.toBeNull();
    expect(bar.querySelector('[data-host-status-mock][data-variant="statusbar"]')).not.toBeNull();
    expect(bar.textContent).toContain("cccc");
    expect(bar.textContent).toContain("3/4");
    expect(bar.textContent).not.toContain("reconnecting");
  });

  it("断线重连时在底栏显示连接状态文字", () => {
    act(() =>
      root.render(
        <AppStatusBar
          hostStatusEnabled={false}
          sseStatus="connecting"
          groupTitle="cccc"
          runningActorCount={0}
          totalActorCount={0}
        />,
      ),
    );
    const bar = host.querySelector("[data-app-status-bar]")!;
    expect(bar.querySelector("[data-host-status-mock]")).toBeNull();
    expect(bar.textContent).toContain("reconnecting");
  });
});
