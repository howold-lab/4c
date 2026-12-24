// @vitest-environment happy-dom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import type { GroupMeta } from "../../types";

import { GroupSidebarSectionHeader } from "./GroupSidebarSectionHeader";
import { GroupSidebar } from "./GroupSidebar";
import { GroupSidebarItem } from "./GroupSidebarItem";
import { SortableGroupItem } from "./SortableGroupItem";

import { BRAND_CARD_CLOSE_DELAY_MS, SidebarBrandName } from "./SidebarBrandName";

vi.mock("./GroupActorStatusBars", () => ({ GroupActorStatusBars: () => null }));

describe("GroupSidebarItem mobile actions", () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;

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

  it.each([GroupSidebarItem, SortableGroupItem])(
    "distinguishes read-only history from a same-named active Group in %s",
    async (Row) => {
      const render = (isCollapsed: boolean) =>
        act(async () =>
          root.render(
            <>
              {[true, false].map((readOnly) => (
                <Row
                  key={String(readOnly)}
                  group={{
                    group_id: readOnly ? "g_history" : "g_active",
                    title: "Alpha",
                    shared: { owner: false, owner_name: "Alice", read_only: readOnly },
                  }}
                  isDark={false}
                  isActive={false}
                  isCollapsed={isCollapsed}
                  onSelect={vi.fn()}
                />
              ))}
            </>,
          ),
        );
      await render(false);
      const [history, active] = host.querySelectorAll("[data-shared-group-badge]");
      expect(history.textContent).toBe("shared.readOnly");
      expect(history.getAttribute("aria-label")).toContain("shared.readOnly");
      expect(history.closest("button")?.title).toContain("shared.readOnly");
      expect(active.textContent).toBe("");
      expect(active.getAttribute("aria-label")).not.toContain("shared.readOnly");
      await render(true);
      const [oldKey, newKey] = host.querySelectorAll('[data-sidebar-group-row="collapsed"]');
      expect(oldKey.getAttribute("aria-label")).toContain("shared.readOnly");
      expect(oldKey.querySelector("svg")).not.toBeNull();
      expect(newKey.getAttribute("aria-label")).not.toContain("shared.readOnly");
    },
  );

  it.each([GroupSidebarItem, SortableGroupItem])(
    "marks a shared Group with its icon and names the owner only in the label in %s",
    async (Row) => {
      const render = (isCollapsed: boolean) =>
        act(async () =>
          root.render(
            <>
              <Row
                group={{
                  group_id: "g_member",
                  title: "Alpha",
                  shared: { owner: false, owner_name: "Alice", read_only: false },
                }}
                isDark={false}
                isActive={false}
                isCollapsed={isCollapsed}
                onSelect={vi.fn()}
              />
              <Row
                group={{
                  group_id: "g_owner",
                  title: "Alpha",
                  shared: { owner: true, read_only: false },
                }}
                isDark={false}
                isActive={false}
                isCollapsed={isCollapsed}
                onSelect={vi.fn()}
              />
              <Row
                group={{
                  group_id: "g_legacy",
                  title: "Alpha",
                  shared: { owner: false, read_only: false },
                }}
                isDark={false}
                isActive={false}
                isCollapsed={isCollapsed}
                onSelect={vi.fn()}
              />
            </>,
          ),
        );
      await render(false);
      const badges = [...host.querySelectorAll("[data-shared-group-badge]")];
      expect(badges.map((badge) => badge.textContent)).toEqual(["", "", ""]);
      expect(badges.every((badge) => badge.querySelector("svg"))).toBe(true);
      expect(badges[0].getAttribute("aria-label")).toContain("shared.badgeMember");

      await render(true);
      const collapsedRows = host.querySelectorAll('[data-sidebar-group-row="collapsed"]');
      expect(collapsedRows).toHaveLength(3);
      expect(collapsedRows[0].getAttribute("aria-label")).toContain("shared.badgeMember");
      expect(collapsedRows[1].getAttribute("aria-label")).toContain("shared.badgeOwner");
      expect(collapsedRows[2].getAttribute("aria-label")).toContain("shared.badge");
    },
  );

  it("keeps a local Group and a same-named shared Group separate in GroupSidebar", async () => {
    const groups: GroupMeta[] = [
      { group_id: "g_local", title: "cccc" },
      {
        group_id: "g_shared_same",
        title: " CCCC ",
        shared: { owner: false, owner_name: "bob", read_only: false },
      },
      {
        group_id: "g_shared_unique",
        title: "Design",
        shared: { owner: false, owner_name: "Alice", read_only: false },
      },
    ];

    const onSelectGroup = vi.fn();
    await act(async () =>
      root.render(
        <GroupSidebar
          orderedGroups={groups}
          archivedGroupIds={[]}
          selectedGroupId="g_local"
          isOpen
          isCollapsed={false}
          sidebarWidth={248}
          isDark={false}
          readOnly={false}
          onSelectGroup={onSelectGroup}
          onClose={vi.fn()}
          onToggleCollapse={vi.fn()}
          onResizeWidth={vi.fn()}
          onReorderSection={vi.fn()}
          onArchiveGroup={vi.fn()}
          onRestoreGroup={vi.fn()}
        />,
      ),
    );
    const rows = [...host.querySelectorAll<HTMLElement>("[data-sidebar-group-row]")];
    expect(rows).toHaveLength(3);
    // 本地同名组无共享徽标，不被覆盖。
    expect(rows[0].querySelector("[data-shared-group-badge]")).toBeNull();
    // 共享组只显示图标，不挤占名字。
    expect(rows[1].querySelector("[data-shared-group-badge]")?.textContent).toBe("");
    expect(rows[2].querySelector("[data-shared-group-badge]")?.textContent).toBe("");

    await act(async () =>
      rows[0].querySelector<HTMLButtonElement>('button[role="button"]')!.click(),
    );
    await act(async () =>
      rows[1].querySelector<HTMLButtonElement>('button[role="button"]')!.click(),
    );
    expect(onSelectGroup.mock.calls).toEqual([["g_local"], ["g_shared_same"]]);
  });

  it("marks the Group a realtime call talks to, beside its name and on its collapsed key", async () => {
    const { useVoiceTargetStore } = await import("../../stores/useVoiceTargetStore");
    const render = (isCollapsed: boolean) =>
      act(async () =>
        root.render(
          <GroupSidebarItem
            group={{ group_id: "g_alpha", title: "Alpha" } as GroupMeta}
            isActive={false}
            isCollapsed={isCollapsed}
            onSelect={vi.fn()}
          />,
        ),
      );
    try {
      await act(async () =>
        useVoiceTargetStore
          .getState()
          .setLive({ kind: "member", group_id: "g_alpha", actor_id: "dev" }),
      );
      await render(false);
      expect(host.querySelector("[data-voice-call-target]")).not.toBeNull();
      expect(host.querySelector('[role="button"]')?.getAttribute("title")).toContain(
        "chat:voiceCall.inCall",
      );
      await render(true);
      const key = host.querySelector<HTMLButtonElement>("[data-sidebar-group-row=collapsed]")!;
      expect(key.querySelector("[data-voice-call-target]")?.className).toContain("right-0.5");
      expect(key.getAttribute("aria-label")).toContain("chat:voiceCall.inCall");
      // Another Group's member, or no call, marks nothing here.
      await act(async () =>
        useVoiceTargetStore
          .getState()
          .setLive({ kind: "member", group_id: "g_beta", actor_id: "dev" }),
      );
      expect(host.querySelector("[data-voice-call-target]")).toBeNull();
    } finally {
      await act(async () => useVoiceTargetStore.getState().setLive(null));
    }
  });

  it("names the Group list for screen readers only and draws no empty row", async () => {
    await act(async () => root.render(<GroupSidebarSectionHeader />));
    // Only the hidden name: no row of padding above the list.
    expect([...host.children].map((child) => child.className)).toEqual(["sr-only"]);
    expect(host.textContent).toBe("workingGroups");
    await act(async () =>
      root.render(<GroupSidebarSectionHeader action={<button type="button">Connect</button>} />),
    );
    const named = [...host.querySelectorAll("*")].filter((node) =>
      [...node.childNodes].some(
        (child) => child.nodeType === 3 && child.textContent === "workingGroups",
      ),
    );
    expect(named.map((node) => node.className)).toEqual(["sr-only"]);
    expect(host.querySelector("button")?.textContent).toBe("Connect");
  });
});

describe("SidebarBrandName", () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;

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

  const name = "workstation-with-a-long-name.local";
  // A closing card stays mounted for its fade-out, so only an open one counts.
  const details = () => document.querySelector('[data-brand-instance-info][data-state="open"]');
  // React derives enter and leave from over and out, as a browser reports them.
  const pointer = (type: string, pointerType: string, relatedTarget: Element | null = null) =>
    new PointerEvent(type, { bubbles: true, pointerType, relatedTarget });

  it("shows the complete instance details while the pointer is over the name", async () => {
    await act(async () =>
      root.render(
        <SidebarBrandName
          productName="CCCC"
          instanceLabel={name}
          instanceOrigin="https://instance.example"
        />,
      ),
    );
    const trigger = host.querySelector<HTMLButtonElement>("[data-brand-name]")!;
    expect(trigger.tagName).toBe("BUTTON");
    expect(trigger.textContent).toBe("CCCC");
    expect(details()).toBeNull();
    await act(async () => trigger.dispatchEvent(pointer("pointerover", "mouse", document.body)));
    expect(details()?.textContent).toContain(name);
    expect(details()?.textContent).toContain("https://instance.example");
    // Moving onto the card keeps it open, so its copy key can be reached.
    vi.useFakeTimers();
    try {
      const card = details() as HTMLElement;
      await act(async () => trigger.dispatchEvent(pointer("pointerout", "mouse", card)));
      await act(async () => card.dispatchEvent(pointer("pointerover", "mouse", trigger)));
      await act(async () => vi.advanceTimersByTime(BRAND_CARD_CLOSE_DELAY_MS * 2));
      expect(details()).not.toBeNull();
      // Leaving both closes it after the short delay.
      await act(async () => card.dispatchEvent(pointer("pointerout", "mouse", document.body)));
      expect(details()).not.toBeNull();
      await act(async () => vi.advanceTimersByTime(BRAND_CARD_CLOSE_DELAY_MS));
      expect(details()).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("copies the public address from the card", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    await act(async () =>
      root.render(
        <SidebarBrandName
          productName="CCCC"
          instanceLabel={name}
          instanceOrigin="https://instance.example"
        />,
      ),
    );
    await act(async () => host.querySelector<HTMLButtonElement>("[data-brand-name]")!.click());
    const copy = document.querySelector<HTMLButtonElement>("[data-brand-copy-origin]")!;
    expect(copy.getAttribute("aria-label")).toBe("copy");
    await act(async () => copy.click());
    expect(writeText).toHaveBeenCalledWith("https://instance.example");
    expect(copy.getAttribute("aria-label")).toBe("copied");
  });
});
