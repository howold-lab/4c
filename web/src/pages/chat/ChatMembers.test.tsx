// @vitest-environment happy-dom
import { act, createRef } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { ChatMembers } from "./ChatMembers";
import { useGroupStore, useModalStore, useUIStore } from "../../stores";
import type { Actor } from "../../types";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

vi.mock("../../services/api/groups", () => ({ fetchGroup: vi.fn(async () => ({ ok: false })) }));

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
});
