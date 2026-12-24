import { useMemo } from "react";
import { useActorDisplayNameMap } from "../../hooks/useActorDisplayName";
import { useGroupStore } from "../../stores";
import type { Actor, AgentState, LedgerEvent } from "../../types";
import { buildGroupBridgeDisplayNameMap } from "../virtualMessageListGroupBridge";

export function useVirtualMessageMetadata(
  messages: LedgerEvent[],
  actors: Actor[],
  agentStates: AgentState[],
  groupId = "",
) {
  // 列表级单点订阅当前组的共享成员表（严格校验 group_id 跨组隔离），避免每气泡订阅整份成员。
  const sharedGroup = useGroupStore((state) =>
    groupId && state.groupDoc?.group_id === groupId ? state.groupDoc.shared_group : undefined,
  );
  const messageTextById = useMemo(() => {
    const values = new Map<string, string>();
    for (const message of messages) {
      const id = String(message?.id || "").trim();
      const data = message?.data as { text?: unknown } | undefined;
      const text = typeof data?.text === "string" ? data.text.trim() : "";
      if (id && text) values.set(id, text);
    }
    return values;
  }, [messages]);

  const agentStateById = useMemo(() => {
    const values = new Map<string, AgentState>();
    for (const state of agentStates || []) values.set(String(state.id || ""), state);
    return values;
  }, [agentStates]);

  // event.by is a principal ID. A title matching a departed sender must
  // never make that sender eligible for a quick reply or terminal action.
  const actorById = useMemo(() => new Map(actors.map((actor) => [actor.id, actor])), [actors]);

  const actorDisplayNames = useActorDisplayNameMap(actors);
  const displayNameMap = useMemo(() => {
    const bridgeNames = buildGroupBridgeDisplayNameMap(messages);
    return bridgeNames.size ? new Map([...actorDisplayNames, ...bridgeNames]) : actorDisplayNames;
  }, [actorDisplayNames, messages]);

  const names = useActorDisplayNameMap(actors, sharedGroup);
  const sharedNames = useMemo(
    () => (sharedGroup ? { wire: sharedGroup.wire_group || groupId, names } : undefined),
    [groupId, names, sharedGroup],
  );
  return { messageTextById, agentStateById, actorById, displayNameMap, sharedNames };
}
