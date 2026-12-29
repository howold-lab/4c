// @vitest-environment happy-dom
import { act, createRef } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { ChatMembers } from "./ChatMembers";
import { useComposerStore, useGroupStore, useModalStore, useUIStore } from "../../stores";
import type { Actor, SharedAgentPresenceState } from "../../types";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

const fetchGroupMock = vi.hoisted(() =>
  vi.fn<
    (
      groupId: string,
      init?: RequestInit & { noCache?: boolean },
    ) => Promise<
      | {
          ok: true;
          result: {
            group: { group_id: string; shared_group?: unknown };
            agent_states?: Record<string, SharedAgentPresenceState>;
          };
        }
      | { ok: false }
    >
  >(async () => ({ ok: false })),
);
vi.mock("../../services/api/groups", () => ({ fetchGroup: fetchGroupMock }));

let wideMatches = true;
vi.mock("../../hooks/useMediaQuery", () => ({ useMediaQuery: () => wideMatches }));

describe("ChatMembers invite entry", () => {
  let host: HTMLDivElement;
  let header: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;
  const previousGroup = useGroupStore.getState();
  const previousModal = useModalStore.getState();
  const previousUI = useUIStore.getState();

  const actors: Actor[] = [{ id: "codex-1", title: "Codex", runtime: "codex", enabled: true }];

  beforeEach(() => {
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    wideMatches = true;
    host = document.createElement("div");
    header = document.createElement("div");
    document.body.append(header, host);
    root = createRoot(host);
    useModalStore.setState({ groupConnectionsId: null });
    useUIStore.setState({ isWebAdmin: true, webReadOnly: false });
    fetchGroupMock.mockReset();
    fetchGroupMock.mockResolvedValue({ ok: false });
  });

  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    header.remove();
    useGroupStore.setState(previousGroup, true);
    useModalStore.setState(previousModal, true);
    useUIStore.setState(previousUI, true);
    vi.restoreAllMocks();
  });

  async function mount(groupId = "g-shared") {
    await act(async () =>
      root.render(
        <ChatMembers
          groupId={groupId}
          actors={actors}
          header={header}
          compact={false}
          canSelect
          selected={[]}
          composer={createRef<HTMLTextAreaElement>()}
        />,
      ),
    );
  }

  it("lets an admin owner open the current Group's invite panel directly on desktop", async () => {
    useGroupStore.setState({
      groupDoc: {
        group_id: "g-shared",
        shared_group: {
          handle: "alice",
          owner: true,
          read_only: false,
          people: [{ handle: "bob", name: "Bob", owner: false, removed: false }],
          agents: [],
        },
      },
    });
    await mount("g-shared");
    const invite = host.querySelector<HTMLButtonElement>("[data-chat-members-invite]");
    expect(invite).not.toBeNull();
    await act(async () => invite!.click());
    expect(useModalStore.getState().groupConnectionsId).toBe("g-shared");
  });

  it("closes the narrow drawer before opening the invite panel for the current Group", async () => {
    wideMatches = false;
    useGroupStore.setState({
      groupDoc: {
        group_id: "g-mobile",
        shared_group: { handle: "alice", owner: true, read_only: false, people: [], agents: [] },
      },
    });
    await mount("g-mobile");
    const trigger = header.querySelector<HTMLButtonElement>("button")!;
    await act(async () => trigger.click());
    const invite = document.querySelector<HTMLButtonElement>("[data-chat-members-invite]");
    expect(invite).not.toBeNull();
    await act(async () => invite!.click());
    expect(useModalStore.getState().groupConnectionsId).toBe("g-mobile");
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  });

  it("hides the invite entry for non-owners, non-admins, and read-only views", async () => {
    useGroupStore.setState({
      groupDoc: {
        group_id: "g-shared",
        shared_group: {
          handle: "bob",
          owner: false,
          read_only: false,
          people: [{ handle: "alice", name: "Alice", owner: true, removed: false }],
          agents: [],
        },
      },
    });
    await mount("g-shared");
    expect(host.querySelector("[data-chat-members-invite]")).toBeNull();

    useGroupStore.setState({
      groupDoc: {
        group_id: "g-shared",
        shared_group: { handle: "alice", owner: true, read_only: false, people: [], agents: [] },
      },
    });
    await act(async () => useUIStore.setState({ isWebAdmin: false, webReadOnly: false }));
    expect(host.querySelector("[data-chat-members-invite]")).toBeNull();

    await act(async () => useUIStore.setState({ isWebAdmin: true, webReadOnly: true }));
    expect(host.querySelector("[data-chat-members-invite]")).toBeNull();
  });

  it("exposes a direct top-bar invite button on local unshared Groups for admins and hides it for read-only/history", async () => {
    useGroupStore.setState({ groupDoc: { group_id: "g-local" } });
    await mount("g-local");
    const headerInvite = header.querySelector<HTMLButtonElement>("[data-chat-header-invite]");
    expect(headerInvite).not.toBeNull();
    await act(async () => headerInvite!.click());
    expect(useModalStore.getState().groupConnectionsId).toBe("g-local");

    await act(async () => useUIStore.setState({ isWebAdmin: false, webReadOnly: false }));
    expect(header.querySelector("[data-chat-header-invite]")).toBeNull();

    await act(async () => {
      useUIStore.setState({ isWebAdmin: true, webReadOnly: false });
      useGroupStore.setState({
        groupDoc: {
          group_id: "g-local",
          shared_group: { handle: "alice", owner: false, read_only: true, people: [], agents: [] },
        },
      });
    });
    expect(header.querySelector("[data-chat-header-invite]")).toBeNull();
  });

  it("renders custom avatars for own actors, runtime logos for shared peers, fallback Bot for unknown runtimes, and dimmed style when disabled", async () => {
    const customActors: Actor[] = [
      {
        id: "w-helper1",
        title: "Helper 1",
        runtime: "codex",
        enabled: true,
        avatar_url: "/api/v1/avatars/w-helper1.png",
      },
      { id: "w-helper2", title: "Helper 2", runtime: "claude", enabled: false },
    ];
    useGroupStore.setState({
      groupDoc: {
        group_id: "g-shared",
        shared_group: {
          handle: "waterbang",
          owner: true,
          read_only: false,
          people: [{ handle: "andy", name: "Andy", owner: false, removed: false }],
          agents: [
            {
              id: "andy-agy",
              handle: "andy",
              title: "z-helper",
              enabled: true,
              runtime: "antigravity",
            },
            {
              id: "andy-unknown",
              handle: "andy",
              title: "legacy-bot",
              enabled: true,
              runtime: "mystery_ai",
            },
          ],
        },
      },
    });
    await act(async () =>
      root.render(
        <ChatMembers
          groupId="g-shared"
          actors={customActors}
          header={header}
          compact={false}
          canSelect
          selected={[]}
          composer={createRef<HTMLTextAreaElement>()}
        />,
      ),
    );
    const imgs = [...host.querySelectorAll("img")].map((img) => img.getAttribute("src") || "");
    expect(imgs.some((src) => src.includes("/api/v1/avatars/w-helper1.png"))).toBe(true);
    const agyImg = host.querySelector<HTMLImageElement>('img[src*="logos/antigravity.svg"]');
    expect(agyImg).not.toBeNull();
    expect(agyImg?.className).toContain("h-[72%]");
    // SharedAgentAvatar must not add outer padding that exposes square corners inside the circular frame.
    const agyAvatar = agyImg?.closest(".rounded-full");
    expect(agyAvatar?.className).not.toContain("p-0.5");
    // Only andy-unknown falls back to the generic Bot icon.
    expect(host.querySelectorAll("[data-shared-agent-fallback]")).toHaveLength(1);
    // Disabled own actor keeps dimmed styling.
    const disabledRow = [...host.querySelectorAll("div")].find((el) =>
      el.textContent?.includes("Helper 2"),
    );
    expect(disabledRow?.querySelector(".opacity-55")).not.toBeNull();
  });

  it("renders remote agent_states, prioritizes local live actor state, scopes task progress to active work, and shows a collapsed activity dot", async () => {
    const sharedGroup = {
      handle: "waterbang",
      owner: true,
      read_only: false,
      people: [{ handle: "ethanai", name: "EthanAI", owner: false, removed: false }],
      agents: [
        {
          id: "remote-work",
          handle: "ethanai",
          title: "Remote Work",
          enabled: true,
          runtime: "codex",
        },
        {
          id: "remote-block",
          handle: "ethanai",
          title: "Remote Block",
          enabled: true,
          runtime: "claude",
        },
        {
          id: "remote-free",
          handle: "ethanai",
          title: "Remote Free",
          enabled: true,
          runtime: "codex",
        },
        {
          id: "remote-stop",
          handle: "ethanai",
          title: "Remote Stop",
          enabled: true,
          runtime: "codex",
        },
        {
          id: "remote-unknown",
          handle: "ethanai",
          title: "Remote Unknown",
          enabled: true,
          runtime: "codex",
        },
      ],
    };
    const localActors: Actor[] = [
      {
        id: "local-dev",
        title: "Local Dev",
        runtime: "claude",
        enabled: true,
        running: true,
        effective_working_state: "working",
      },
      {
        id: "local-idle",
        title: "Local Idle",
        runtime: "codex",
        enabled: true,
        running: true,
        effective_working_state: "idle",
      },
    ];
    fetchGroupMock.mockResolvedValue({
      ok: true,
      result: {
        group: { group_id: "g-live", shared_group: sharedGroup },
        agent_states: {
          "local-dev": "free",
          "local-idle": "free",
          "remote-work": "working",
          "remote-block": "blocked",
          "remote-free": "free",
          "remote-stop": "stopped",
          "remote-unknown": "unknown",
        },
      },
    });
    useGroupStore.setState({
      selectedGroupId: "g-live",
      groupDoc: { group_id: "g-live", shared_group: sharedGroup },
      groupContext: {
        agent_states: [
          { id: "local-dev", hot: { active_task_id: "T1367", focus: "右侧成员栏状态" } },
          { id: "local-idle", hot: { active_task_id: "T9999", focus: "stale task" } },
          { id: "remote-block", hot: { active_task_id: "T1364", focus: "等待人工确认" } },
        ],
      },
    });

    await act(async () => {
      root.render(
        <ChatMembers
          groupId="g-live"
          actors={localActors}
          header={header}
          compact={false}
          canSelect
          selected={[]}
          composer={createRef<HTMLTextAreaElement>()}
        />,
      );
      await Promise.resolve();
    });

    const rowFor = (name: string) =>
      [...host.querySelectorAll<HTMLElement>("[data-agent-presence]")].find((el) =>
        el.textContent?.includes(name),
      );

    // 本机实时 working 覆盖滞后的 agent_states="free"，并紧凑展示当前任务号与完整 tooltip
    const localDev = rowFor("Local Dev")!;
    expect(localDev.dataset.agentPresence).toBe("working");
    expect(localDev.querySelector('[data-agent-presence-ring="working"]')).not.toBeNull();
    expect(localDev.querySelector('[data-agent-status-label="working"]')?.textContent).toBe(
      "T1367",
    );
    expect(localDev.getAttribute("title")).toContain("右侧成员栏状态");

    // 本机空闲不展示过时任务号，界面保持克制留白
    const localIdle = rowFor("Local Idle")!;
    expect(localIdle.dataset.agentPresence).toBe("free");
    expect(localIdle.querySelector("[data-agent-presence-ring]")).toBeNull();
    expect(localIdle.querySelector("[data-agent-status-label]")).toBeNull();
    expect(localIdle.textContent).not.toContain("T9999");

    // 远端 5 种状态完整映射：working 无任务号时仅以同心旋转环提示，行内不渲染多余「工作中」文字
    const remoteWork = rowFor("Remote Work")!;
    expect(remoteWork.dataset.agentPresence).toBe("working");
    const remoteWorkRing = remoteWork.querySelector('[data-agent-presence-ring="working"]');
    expect(remoteWorkRing).not.toBeNull();
    expect(remoteWorkRing?.getAttribute("class")).toContain("animate-[spin_1.4s_linear_infinite]");
    expect(remoteWorkRing?.getAttribute("class")).toContain("inset-0");
    expect(remoteWorkRing?.getAttribute("class")).toContain("h-full w-full");
    expect(remoteWorkRing?.getAttribute("class")).not.toContain("-inset-");
    expect(remoteWork.querySelector('[data-agent-status-label="working"]')).toBeNull();
    expect(remoteWork.getAttribute("title")).toContain("memberList.status.working");

    const remoteBlock = rowFor("Remote Block")!;
    expect(remoteBlock.dataset.agentPresence).toBe("blocked");
    const remoteBlockRing = remoteBlock.querySelector('[data-agent-presence-ring="blocked"]');
    expect(remoteBlockRing).not.toBeNull();
    expect(remoteBlockRing?.getAttribute("class")).toContain("inset-0");
    expect(remoteBlockRing?.getAttribute("class")).toContain("h-full w-full");
    expect(remoteBlockRing?.getAttribute("class")).not.toContain("-inset-");
    expect(remoteBlock.querySelector('[data-agent-status-label="blocked"]')?.textContent).toBe(
      "memberList.status.blocked",
    );
    expect(remoteBlock.getAttribute("title")).toContain("T1364");
    expect(remoteBlock.getAttribute("title")).toContain("等待人工确认");

    const remoteFree = rowFor("Remote Free")!;
    expect(remoteFree.dataset.agentPresence).toBe("free");
    expect(remoteFree.querySelector("[data-agent-status-label]")).toBeNull();

    const remoteStop = rowFor("Remote Stop")!;
    expect(remoteStop.dataset.agentPresence).toBe("stopped");
    expect(remoteStop.querySelector('[data-agent-status-label="stopped"]')?.textContent).toBe(
      "memberList.status.stopped",
    );

    const remoteUnknown = rowFor("Remote Unknown")!;
    expect(remoteUnknown.dataset.agentPresence).toBe("unknown");
    expect(remoteUnknown.querySelector("[data-agent-presence-ring]")).toBeNull();
    expect(remoteUnknown.querySelector("[data-agent-status-label]")).toBeNull();

    // 展开态顶部入口按钮不重复显示微点；折叠后出现阻塞态优先微点
    const toggleBtn = header.querySelector<HTMLButtonElement>("button")!;
    expect(toggleBtn.querySelector("[data-chat-members-activity]")).toBeNull();
    await act(async () => toggleBtn.click());
    expect(
      toggleBtn
        .querySelector("[data-chat-members-activity]")
        ?.getAttribute("data-chat-members-activity"),
    ).toBe("blocked");
  });

  it("stays quiet when an older daemon omits agent_states and ignores context from another Group", async () => {
    const sharedGroup = {
      handle: "alice",
      owner: true,
      read_only: false,
      people: [{ handle: "bob", name: "Bob", owner: false, removed: false }],
      agents: [{ id: "bob-bot", handle: "bob", title: "Bob Bot", enabled: true, runtime: "codex" }],
    };
    fetchGroupMock.mockResolvedValue({
      ok: true,
      result: { group: { group_id: "g-legacy", shared_group: sharedGroup } },
    });
    useGroupStore.setState({
      selectedGroupId: "g-other",
      groupDoc: { group_id: "g-legacy", shared_group: sharedGroup },
      groupContext: {
        agent_states: [{ id: "local-a", hot: { active_task_id: "T8888", focus: "other group" } }],
      },
    });
    await act(async () => {
      root.render(
        <ChatMembers
          groupId="g-legacy"
          actors={[
            {
              id: "local-a",
              title: "Local A",
              runtime: "codex",
              enabled: true,
              running: true,
              effective_working_state: "working",
            },
          ]}
          header={header}
          compact={false}
          canSelect
          selected={[]}
          composer={createRef<HTMLTextAreaElement>()}
        />,
      );
      await Promise.resolve();
    });

    const bobRow = [...host.querySelectorAll<HTMLElement>("button")].find((el) =>
      el.textContent?.includes("Bob Bot"),
    )!;
    expect(bobRow.dataset.agentPresence).toBeUndefined();
    expect(bobRow.querySelector("[data-agent-status-label]")).toBeNull();
    // 跨群 groupContext 不得串出 T8888
    expect(host.textContent).not.toContain("T8888");
  });

  it("delegates member clicks to custom onSelect when provided (e.g. from a member tab)", async () => {
    const onSelect = vi.fn();
    const sharedGroup = {
      handle: "waterbang",
      owner: true,
      read_only: false,
      people: [{ handle: "ethanai", name: "EthanAI", owner: false, removed: false }],
      agents: [
        {
          id: "ethanai-developer",
          handle: "ethanai",
          title: "developer",
          enabled: true,
          runtime: "antigravity",
        },
      ],
    };
    useComposerStore.setState({
      activeGroupId: "g-tab",
      toText: "",
      replyTarget: null,
      destGroupId: "",
    });
    useGroupStore.setState({
      selectedGroupId: "g-tab",
      groupDoc: { group_id: "g-tab", shared_group: sharedGroup },
    });

    await act(async () => {
      root.render(
        <ChatMembers
          groupId="g-tab"
          actors={[
            { id: "claude-1", title: "dev", runtime: "antigravity", enabled: true },
            { id: "design", title: "design", runtime: "antigravity", enabled: true },
            { id: "off-bot", title: "off-bot", runtime: "claude", enabled: false },
          ]}
          header={header}
          compact={false}
          canSelect
          selected={["claude-1"]}
          composer={createRef<HTMLTextAreaElement>()}
          onSelect={onSelect}
        />,
      );
      await Promise.resolve();
    });

    const remoteBtn = [...host.querySelectorAll<HTMLButtonElement>("button")].find((el) =>
      el.textContent?.includes("ethanai-developer"),
    );
    const localBtn = [...host.querySelectorAll<HTMLButtonElement>("button")].find((el) =>
      el.textContent?.includes("design"),
    );
    const disabledBtn = [...host.querySelectorAll<HTMLButtonElement>("button")].find((el) =>
      el.textContent?.includes("off-bot"),
    );
    expect(remoteBtn).toBeTruthy();
    expect(localBtn).toBeTruthy();
    expect(disabledBtn).toBeUndefined();

    await act(async () => {
      remoteBtn!.click();
      localBtn!.click();
    });
    expect(onSelect).toHaveBeenNthCalledWith(1, "ethanai-developer");
    expect(onSelect).toHaveBeenNthCalledWith(2, "design");
    expect(useComposerStore.getState().toText).toBe("");
  });
});
