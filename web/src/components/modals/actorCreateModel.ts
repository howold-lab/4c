export function resolveNewActorId(actorId: string, suggestedActorId: string): string {
  return String(actorId || "").trim() || String(suggestedActorId || "").trim();
}

/** Keep the suggestion short even when the server assigned a member-scoped ID. */
export function suggestActorId(prefix: string, ids: string[], memberHandle?: string): string {
  const existing = new Set(ids);
  for (let i = 1; i <= 999; i++) {
    const name = `${prefix}-${i}`;
    if (existing.has(name)) continue;
    if (memberHandle && existing.has(`${memberHandle}-${name}`)) continue;
    return name;
  }
  return `${prefix}-${Date.now()}`;
}
