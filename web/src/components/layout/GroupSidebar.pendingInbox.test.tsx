// @vitest-environment happy-dom
import { act, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vite-plus/test";
import { PendingSummaryContext } from "../../features/pendingReplies/context";
import { useModalA11y } from "../../hooks/useModalA11y";
import { useUIStore } from "../../stores/useUIStore";
import type { GroupMeta } from "../../types";
import { GroupSidebar, type GroupSidebarProps } from "./GroupSidebar";

// The status bars load each Group's members; these tests do not cover them.
vi.mock("./GroupActorStatusBars", () => ({ GroupActorStatusBars: () => null }));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: "en" } }),
}));

const noop = () => {};
const sidebar: GroupSidebarProps = {
  orderedGroups: [
    { group_id: "working", title: "Working" },
    { group_id: "archived", title: "Archived group" },
  ] as GroupMeta[],
  archivedGroupIds: ["archived"],
  selectedGroupId: "working",
  isOpen: true,
  isCollapsed: false,
  sidebarWidth: 248,
  isDark: false,
  readOnly: true,
  onSelectGroup: noop,
  onClose: noop,
  onToggleCollapse: noop,
  onResizeWidth: noop,
  onReorderSection: noop,
  onArchiveGroup: noop,
  onRestoreGroup: noop,
};
const context = {
  summaries: {
    working: { state: "fresh" as const, pending: 2 },
    archived: { state: "fresh" as const, pending: 1 },
  },
  refresh: noop,
};

afterEach(() => {
  useUIStore.setState({ showPendingPrompts: true });
  localStorage.removeItem("cccc-pending-prompts");
});

it("offers the list of every Group's requests with the total, expanded and collapsed", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onOpen = vi.fn();
  const render = (props: Partial<GroupSidebarProps>) =>
    act(async () =>
      root.render(
        <PendingSummaryContext.Provider value={context}>
          <GroupSidebar {...sidebar} {...props} />
        </PendingSummaryContext.Provider>,
      ),
    );
  const expand = () =>
    host.querySelector<HTMLButtonElement>('button[aria-label^="expandSidebar"]')!;
  try {
    await render({ pendingInbox: { active: false, onOpen } });
    const row = host.querySelector('[data-sidebar-pending-inbox=""]')!;
    expect(row.textContent).toContain("pendingInbox");
    expect(row.querySelector("[data-pending-state]")?.textContent).toContain("3");
    const entry = row.querySelector("button")!;
    expect(entry.getAttribute("aria-current")).toBeNull();
    await act(async () => entry.click());
    expect(onOpen).toHaveBeenCalledTimes(1);
    await render({ pendingInbox: { active: true, onOpen } });
    expect(
      host.querySelector('[data-sidebar-pending-inbox=""] button')!.getAttribute("aria-current"),
    ).toBe("page");

    // Collapsed, the total moves from the expand button to the entry.
    await render({ isCollapsed: true, pendingInbox: { active: false, onOpen } });
    const rail = host.querySelector<HTMLButtonElement>('[data-sidebar-pending-inbox="collapsed"]')!;
    expect(rail.querySelector("[data-pending-state]")?.textContent).toContain("3");
    expect(rail.getAttribute("aria-label")).toContain("pendingInbox");
    expect(expand().querySelector("[data-pending-state]")).toBeNull();
    expect(expand().getAttribute("aria-label")).toBe("expandSidebar");
    await act(async () => rail.click());
    expect(onOpen).toHaveBeenCalledTimes(2);

    // Without the entry, the expand button keeps the total.
    await render({ isCollapsed: true });
    expect(host.querySelector("[data-sidebar-pending-inbox]")).toBeNull();
    expect(expand().querySelector("[data-pending-state]")).not.toBeNull();

    // With the indicators turned off there is no entry.
    useUIStore.getState().setShowPendingPrompts(false);
    await render({ pendingInbox: { active: false, onOpen } });
    expect(host.querySelector("[data-sidebar-pending-inbox]")).toBeNull();
    await render({ isCollapsed: true, pendingInbox: { active: false, onOpen } });
    expect(host.querySelector("[data-sidebar-pending-inbox]")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});

it("clears mobile drawer open state on widening so returning to phone width does not hijack Escape from an upper modal", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  useUIStore.setState({ isSmallScreen: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onUpperClose = vi.fn();

  function Harness() {
    const [drawerOpen, setDrawerOpen] = useState(true);
    const [upperOpen, setUpperOpen] = useState(true);
    const upper = useModalA11y(upperOpen, () => {
      setUpperOpen(false);
      onUpperClose();
    });
    return (
      <PendingSummaryContext.Provider value={context}>
        <GroupSidebar {...sidebar} isOpen={drawerOpen} onClose={() => setDrawerOpen(false)} />
        {upperOpen ? (
          <div ref={upper.modalRef} role="dialog" aria-label="Upper modal">
            <button type="button">Upper action</button>
          </div>
        ) : null}
      </PendingSummaryContext.Provider>
    );
  }

  try {
    await act(async () => root.render(<Harness />));
    // 窗口拉宽切到桌面，再缩回手机宽。
    await act(async () => useUIStore.setState({ isSmallScreen: false }));
    await act(async () => useUIStore.setState({ isSmallScreen: true }));
    // 按 Escape 应关闭眼前的上层弹窗，而不应被复活的底层侧栏抽屉劫持。
    await act(async () => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
    });
    expect(onUpperClose).toHaveBeenCalledTimes(1);
  } finally {
    useUIStore.setState({ isSmallScreen: false });
    await act(async () => root.unmount());
    host.remove();
  }
});

it("keeps the initial phone drawer open when isSmallScreen hydrates from false to true on first load", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  useUIStore.setState({ isSmallScreen: false });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const onClose = vi.fn();

  try {
    // 模拟手机打开 /ui/ 无 ?group= 时：初始 isSmallScreen=false、sidebarOpen=true，随后 App effect 更新为 true。
    await act(async () =>
      root.render(
        <PendingSummaryContext.Provider value={context}>
          <GroupSidebar {...sidebar} isOpen={true} onClose={onClose} />
        </PendingSummaryContext.Provider>,
      ),
    );
    await act(async () => useUIStore.setState({ isSmallScreen: true }));
    expect(onClose).not.toHaveBeenCalled();
  } finally {
    useUIStore.setState({ isSmallScreen: false });
    await act(async () => root.unmount());
    host.remove();
  }
});
