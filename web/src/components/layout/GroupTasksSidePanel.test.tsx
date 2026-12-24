// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { useTaskViewStore } from "../../features/taskView/taskViewStore";
import { useGroupStore, useUIStore } from "../../stores";
import { GroupTasksSidePanel } from "./GroupTasksSidePanel";

const mockEntries = vi.hoisted(() => ({
  current: [] as Array<{ id: string; title: string; status: string }>,
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) =>
      options ? `${key}:${JSON.stringify(options)}` : key,
  }),
}));

vi.mock("../../hooks/chat/useGroupTaskIndex", () => ({
  useGroupTaskIndex: () => ({
    ready: true,
    entries: mockEntries.current,
    byId: new Map(mockEntries.current.map((e) => [e.id, e])),
  }),
}));

describe("GroupTasksSidePanel", () => {
  let host: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
    useGroupStore.setState({ selectedGroupId: "g1" });
    useUIStore.setState({ webReadOnly: false });
    useTaskViewStore.getState().close();
    mockEntries.current = [];
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    useTaskViewStore.getState().close();
  });

  it("lists active tasks only, opens task conversation on click, and returns to all messages in one click", async () => {
    mockEntries.current = [
      { id: "T1", title: "Alpha task", status: "active" },
      { id: "T2", title: "Beta task", status: "active" },
      { id: "T3", title: "Done task", status: "done" },
    ];
    await act(async () =>
      root.render(<GroupTasksSidePanel groupId="g1" onClose={vi.fn()} onOpenBoard={vi.fn()} />),
    );
    expect(host.querySelectorAll("[data-tasks-panel-item]").length).toBe(2);

    const t1 = host.querySelector<HTMLButtonElement>('[data-tasks-panel-item="T1"]')!;
    await act(async () => t1.click());
    expect(useTaskViewStore.getState().view).toEqual({
      groupId: "g1",
      taskId: "T1",
      title: "Alpha task",
    });
    expect(t1.getAttribute("aria-current")).toBe("page");

    // 顶部「全部消息」按钮一步退回
    const backAll = host.querySelector<HTMLButtonElement>("[data-tasks-panel-all]")!;
    await act(async () => backAll.click());
    expect(useTaskViewStore.getState().view).toBeNull();
    expect(backAll.getAttribute("aria-current")).toBe("page");
  });

  it("shows a local filter input when there are many active tasks", async () => {
    mockEntries.current = Array.from({ length: 8 }, (_, idx) => ({
      id: `T${idx + 1}`,
      title: idx === 5 ? "Special Search Target" : `Active item ${idx + 1}`,
      status: "active",
    }));
    await act(async () => root.render(<GroupTasksSidePanel groupId="g1" onClose={vi.fn()} />));
    const filter = host.querySelector<HTMLInputElement>("[data-tasks-panel-filter]");
    expect(filter).not.toBeNull();
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(
        filter,
        "special",
      );
      filter!.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(host.querySelectorAll("[data-tasks-panel-item]").length).toBe(1);
    expect(host.querySelector('[data-tasks-panel-item="T6"]')).not.toBeNull();
  });
});
