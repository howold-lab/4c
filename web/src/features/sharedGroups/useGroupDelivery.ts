import { useEffect, useMemo } from "react";
import { create } from "zustand";
import type { LedgerEvent } from "../../types";
import { readSharedStatus, type SharedGroupSummary } from "./sharedGroupApi";

type Progress = {
  groupId: string;
  wire: string;
  author: string;
  peers: { handle: string; name: string; seq: number }[];
  /** 共享文件夹里等人决定的事。 */
  waiting: number;
};

const useProgress = create<{ current: Progress | null }>(() => ({ current: null }));

function progressOf(group: SharedGroupSummary): Progress | null {
  const author = group.handle;
  if (!author || !group.shared || group.read_only || group.leaving || group.dissolved) return null;
  const members = group.members ?? [];
  if (!members.some((m) => m.handle === author && !m.removed)) return null;
  const peers = members
    .filter((m) => !m.removed && m.handle !== author)
    .map((member) => {
      const name = member.name.trim() || member.handle;
      const seq = member.received?.[author] ?? 0;
      return {
        handle: member.handle,
        name: name === member.handle ? name : `${name} · ${member.handle}`,
        seq: Number.isSafeInteger(seq) && seq > 0 ? seq : 0,
      };
    });
  return {
    groupId: group.group_id,
    wire: group.wire_group ?? group.group_id,
    author,
    peers,
    waiting: group.folder_waiting ?? -1,
  };
}

/** One status request for the active group, shared by every visible message. */
export function useGroupDeliveryTracker(groupId: string, wire: string, author: string) {
  useEffect(() => {
    if (!groupId || !wire || !author) return;
    let stopped = false;
    let timer: number | undefined;
    let busy = false;
    const refresh = async () => {
      if (stopped || busy) return;
      window.clearTimeout(timer);
      if (document.hidden) return;
      busy = true;
      try {
        const result = await readSharedStatus(groupId);
        if (stopped) return;
        const group = result.ok && result.result.groups.find((entry) => entry.group_id === groupId);
        const next = group ? progressOf(group) : null;
        const current = next?.wire === wire && next.author === author ? next : null;
        // 同步繁忙时没有数字，沿用上一次的，提示不会闪。
        if (current && current.waiting < 0)
          current.waiting = useProgress.getState().current?.waiting ?? 0;
        if (JSON.stringify(current) !== JSON.stringify(useProgress.getState().current))
          useProgress.setState({ current });
      } finally {
        busy = false;
        if (!stopped) timer = window.setTimeout(refresh, 5000);
      }
    };
    document.addEventListener("visibilitychange", refresh);
    void refresh();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", refresh);
      useProgress.setState({ current: null });
    };
  }, [groupId, wire, author]);
}

export function useFolderWaiting(groupId: string) {
  return useProgress((s) => (s.current?.groupId === groupId ? s.current.waiting : 0));
}

export function groupDelivery(event: LedgerEvent, current: Progress | null) {
  if (
    !current ||
    event.kind !== "chat.message" ||
    event.by !== "user" ||
    event.group_id !== current.groupId
  )
    return null;
  const data = event.data as
    | { sg?: { author?: string; seq?: number; wire_group?: string }; to?: string[] }
    | undefined;
  const sg = data?.sg;
  const seq = sg?.seq ?? 0;
  if (
    !sg ||
    sg.author !== current.author ||
    (sg.wire_group ?? event.group_id) !== current.wire ||
    !Number.isSafeInteger(seq) ||
    seq < 1
  )
    return null;
  const received: string[] = [],
    pending: string[] = [];
  const audience = data?.to;
  const peopleOnly =
    Array.isArray(audience) &&
    audience.length > 0 &&
    audience.every((id) => typeof id === "string" && (id === "user" || id.startsWith("user:")));
  for (const member of current.peers) {
    if (peopleOnly && !audience.includes(`user:${member.handle}`)) continue;
    (member.seq >= seq ? received : pending).push(member.name);
  }
  return received.length || pending.length ? { received, pending } : null;
}

export function useGroupDelivery(event: LedgerEvent) {
  const progress = useProgress((s) =>
    event.by === "user" && event.group_id === s.current?.groupId ? s.current : null,
  );
  return useMemo(() => groupDelivery(event, progress), [event, progress]);
}
