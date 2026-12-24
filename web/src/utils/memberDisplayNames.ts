import type { Actor, SharedGroupAgent, SharedGroupPerson } from "../types";
import { CHET_NAME, CHET_SELECTOR } from "./chetIdentity";

type Member = Pick<Actor, "id" | "title">;

export type SharedDisplayGroup = {
  handle?: string;
  people?: readonly SharedGroupPerson[];
  agents?: readonly SharedGroupAgent[];
};

export const CHAT_RESERVED_NAMES = [
  "@all",
  "@foreman",
  "@peers",
  "@user",
  CHET_SELECTOR,
  CHET_NAME,
];

export function memberLabel(member: Member): string {
  return member.title?.trim().replace(/\s+/g, " ") || member.id;
}

export function labelWithId(label: string, id: string): string {
  return label.toLowerCase() === id.toLowerCase() ? `ID ${id}` : `${label} · ${id}`;
}

/** Only for display. Count names before hiding a folded member or the current invitee. */
export function memberDisplayNames(
  members: readonly Member[],
  reserved: readonly string[],
): Map<string, string> {
  const labels = new Map<string, string>();
  const counts = new Map(reserved.map((name) => [name.toLowerCase(), 1]));
  for (const member of members) {
    if (!member.id) continue;
    const label = memberLabel(member);
    labels.set(member.id, label);
    const key = label.toLowerCase();
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  for (const [id, label] of labels) {
    if ((counts.get(label.toLowerCase()) ?? 0) > 1) labels.set(id, labelWithId(label, id));
  }
  return labels;
}

/**
 * 共享群聊统一名称表（仅用于前端显示，不改底层地址）：
 * 将本机 actors、远端共享 agents 与共享真人成员（含已移出成员以保留旧记录署名）
 * 按 ID 去重后直接交给现有 memberDisplayNames 统一消歧。
 */
export function sharedGroupDisplayNames(
  actors: readonly Member[],
  shared: SharedDisplayGroup | null | undefined,
  reserved: readonly string[],
): Map<string, string> {
  if (!shared) return memberDisplayNames(actors, reserved);

  const merged: Member[] = [];
  const seen = new Set<string>();
  const push = (id: string, title?: string) => {
    if (!id || seen.has(id)) return;
    seen.add(id);
    merged.push({ id, title });
  };

  for (const actor of actors) push(actor.id, actor.title);
  for (const agent of shared.agents ?? []) push(agent.id, agent.title);
  for (const person of shared.people ?? []) {
    const handle = String(person.handle || "").trim();
    if (!handle) continue;
    push(`user:${handle}`, String(person.name || "").trim() || handle);
  }
  return memberDisplayNames(merged, reserved);
}
