// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vite-plus/test";
import { useGroupStore } from "../../stores";
import type { Actor, LedgerEvent } from "../../types";
import { useVirtualMessageMetadata } from "./useVirtualMessageMetadata";

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });

const message = (id: string, by = "peer", data: Record<string, unknown> = {}) =>
  ({ id, kind: "chat.message", by, data: { text: id, ...data } }) as unknown as LedgerEvent;

it("only gives sender actions to an exact current ID, even when names are reused", async () => {
  const lookalike = { id: "other", title: "Sam" };
  const upper = { id: "Sam", title: "Editor" };
  const lower = { id: "sam", title: "Reviewer" };
  const messages = [message("m1", "sam", { sender_title: "Reviewer" })];
  const root = createRoot(document.createElement("div"));
  let members = new Map<string, Actor>();
  function Probe({ actors }: { actors: Actor[] }) {
    members = useVirtualMessageMetadata(messages, actors, []).actorById;
    return null;
  }
  try {
    await act(async () => root.render(<Probe actors={[lookalike, upper, lower]} />));
    expect(members.get("Sam")).toBe(upper);
    expect(members.get("sam")).toBe(lower);
    await act(async () => root.render(<Probe actors={[upper, lookalike]} />));
    expect(members.has("sam")).toBe(false);
    expect(members.get("Sam")).toBe(upper);
    expect(members.get("other")).toBe(lookalike);
  } finally {
    await act(async () => root.unmount());
  }
});

// Every message row receives the name map. A new message without a Group Bridge alias keeps it,
// so the map alone no longer re-renders the rows; any change of a name shows in the same render.
it("keeps the display-name map for new messages and updates it when a name changes", async () => {
  const maps: Map<string, string>[] = [];
  function Probe({ messages, actors }: { messages: LedgerEvent[]; actors: Actor[] }) {
    maps.push(useVirtualMessageMetadata(messages, actors, []).displayNameMap);
    return null;
  }
  const peer = [{ id: "peer", title: "Peer" }] as Actor[];
  const root = createRoot(document.createElement("div"));
  const show = (messages: LedgerEvent[], actors = peer) =>
    act(async () => root.render(<Probe messages={messages} actors={actors} />));
  try {
    await show([message("m1")]);
    await show([message("m1"), message("m2")]);
    expect(maps[1]).toBe(maps[0]);

    await show([message("m1"), message("m2")], [{ id: "peer", title: "Renamed" }] as Actor[]);
    expect(maps[2].get("peer")).toBe("Renamed");
    expect(maps[1].get("peer")).toBe("Peer");
    await show([message("m1"), message("m2")], []);
    expect(maps[3].has("peer")).toBe(false);

    const bridged = message("m3", "group_bridge:x", { source_user_name: "Remote" });
    await show([message("m1"), bridged]);
    expect(maps[4].get("group_bridge:x")).toBe("Remote");
    expect(maps[4].get("peer")).toBe("Peer");
    await show([message("m1"), message("m2")]);
    expect(maps[5].has("group_bridge:x")).toBe(false);
  } finally {
    act(() => root.unmount());
  }
});

it("resolves shared Group humans and remote agents cleanly, handles collisions, and isolates Groups", async () => {
  const previous = useGroupStore.getState();
  const root = createRoot(document.createElement("div"));
  const maps: Map<string, string>[] = [];
  function Probe({
    groupId,
    messages,
    actors,
  }: {
    groupId: string;
    messages: LedgerEvent[];
    actors: Actor[];
  }) {
    const meta = useVirtualMessageMetadata(messages, actors, [], groupId);
    maps.push(meta.sharedNames?.names ?? meta.displayNameMap);
    return null;
  }
  try {
    useGroupStore.setState({
      groupDoc: {
        group_id: "g_shared",
        shared_group: {
          handle: "bob",
          read_only: false,
          people: [
            { handle: "alice", name: "alice", removed: false },
            { handle: "carol", name: "carol", removed: false },
            { handle: "old", name: "旧成员", removed: true },
          ],
          agents: [{ id: "reviewer", handle: "alice", title: "代码审阅", enabled: true }],
        },
      },
    });
    const localActors = [{ id: "dev-1", title: "Dev" }] as Actor[];
    await act(async () =>
      root.render(
        <Probe groupId="g_shared" messages={[message("m1", "user:alice")]} actors={localActors} />,
      ),
    );
    expect(maps[0].get("user:alice")).toBe("alice");
    expect(maps[0].get("user:carol")).toBe("carol");
    expect(maps[0].get("user:old")).toBe("旧成员");
    expect(maps[0].get("reviewer")).toBe("代码审阅");
    expect(maps[0].get("dev-1")).toBe("Dev");

    // 同一组来新普通消息时，displayNameMap 引用保持稳定。
    await act(async () =>
      root.render(
        <Probe
          groupId="g_shared"
          messages={[message("m1", "user:alice"), message("m2", "user:carol")]}
          actors={localActors}
        />,
      ),
    );
    expect(maps[1]).toBe(maps[0]);

    // 跨组隔离：打开其他组时绝不混入 g_shared 的共享成员映射。
    await act(async () =>
      root.render(
        <Probe groupId="g_other" messages={[message("m1", "user:alice")]} actors={localActors} />,
      ),
    );
    expect(maps[2].has("user:alice")).toBe(false);
    expect(maps[2].has("reviewer")).toBe(false);

    // 同名真人、不同人同名 Agent、同一人内多个同名 Agent 与真人/Agent 同名均能清晰区分。
    useGroupStore.setState({
      groupDoc: {
        group_id: "g_shared",
        shared_group: {
          handle: "bob",
          read_only: false,
          people: [
            { handle: "alice1", name: "Alice", removed: false },
            { handle: "alice2", name: "Alice", removed: false },
            { handle: "carol", name: "carol", removed: false },
          ],
          agents: [
            { id: "alice1-r1", handle: "alice1", title: "代码审阅", enabled: true },
            { id: "alice1-r2", handle: "alice1", title: "代码审阅", enabled: true },
            { id: "carol-r1", handle: "carol", title: "代码审阅", enabled: true },
            { id: "carol-bot", handle: "carol", title: "carol", enabled: true },
          ],
        },
      },
    });
    await act(async () =>
      root.render(<Probe groupId="g_shared" messages={[message("m1")]} actors={localActors} />),
    );
    const map = maps[3];
    expect(map.get("user:alice1")).toBe("Alice · user:alice1");
    expect(map.get("user:alice2")).toBe("Alice · user:alice2");
    expect(map.get("carol-r1")).toBe("代码审阅 · carol-r1");
    expect(map.get("alice1-r1")).toBe("代码审阅 · alice1-r1");
    expect(map.get("alice1-r2")).toBe("代码审阅 · alice1-r2");
    expect(map.get("user:carol")).toBe("carol · user:carol");
    expect(map.get("carol-bot")).toBe("carol · carol-bot");
    expect(map.has("user:bob")).toBe(false);
  } finally {
    await act(async () => root.unmount());
    useGroupStore.setState(previous, true);
  }
});
