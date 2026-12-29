import type { Actor, ChatMessageData, LedgerEvent, StreamingActivity } from "../../types";

/**
 * 纯函数流式文本与命令摘要净化器：
 * 1. `stripSilentStreamTokens`：对齐后端 `direct_reply.rs::strip_silent_tokens`，
 *    实时剥离首尾单独成行或直接粘连的 `[NO_REPLY]` / `<NO_REPLY>` 静默标记，保留正文中正常提及。
 * 2. `stripShellEnvSetupPrefix`：在单行命令摘要中跳过前导 `export PATH=... &&` / `source nvm.sh &&`
 *    及换行被压平为空格后的环境变量导出样板前缀，直接露出实际执行的命令（展开详情仍保留完整原命令）。
 */

function isSilentLineToken(token: string): boolean {
  const unquoted = token
    .trim()
    .replace(/^`+|`+$/g, "")
    .trim();
  return /^(?:\[no_reply\]|<no_reply>|no_reply)$/i.test(unquoted);
}

const PARTIAL_SILENT_MARKER_RE = /(?:^|\n)`?[[<]n(?:o(?:_(?:r(?:e(?:p(?:l(?:y)?)?)?)?)?)?)?$/i;

export function stripSilentStreamTokens(rawText: string | undefined | null): string {
  let s = String(rawText || "").trim();
  while (s) {
    if (isSilentLineToken(s)) return "";

    const firstNewline = s.indexOf("\n");
    if (firstNewline >= 0) {
      const firstLine = s.slice(0, firstNewline);
      if (isSilentLineToken(firstLine)) {
        s = s.slice(firstNewline + 1).trimStart();
        continue;
      }
      const lastNewline = s.lastIndexOf("\n");
      const lastLine = s.slice(lastNewline + 1);
      if (isSilentLineToken(lastLine)) {
        s = s.slice(0, lastNewline).trimEnd();
        continue;
      }
    }

    const headMatch = /^(?:`+\s*)?(?:\[no_reply\]|<no_reply>)(?:\s*`+)?/i.exec(s);
    if (headMatch) {
      s = s.slice(headMatch[0].length).trimStart();
      continue;
    }

    const tailMatch = /(?:`+\s*)?(?:\[no_reply\]|<no_reply>)(?:\s*`+)?$/i.exec(s);
    if (tailMatch) {
      s = s.slice(0, s.length - tailMatch[0].length).trimEnd();
      continue;
    }

    const partialMatch = PARTIAL_SILENT_MARKER_RE.exec(s);
    if (partialMatch) {
      s = s.slice(0, partialMatch.index).trimEnd();
      continue;
    }

    break;
  }
  return s;
}

function collapseOneLine(value: string): string {
  return value.replace(/\s+/g, " ").trim();
}

/**
 * 剥离实时流文本块中的 `[NO_REPLY]` 静默标记以及当前活跃会话期间早已落盘进账本的正式回复正文，
 * 防止后台续接（如 Stand-up 静默巡检）或用户新发 `Queued` 消息时，在底部重新倒挂已发送的旧正文。
 */
export function stripSettledReplyFromStreamBlock(
  rawBlockText: string | undefined | null,
  settledReplyTexts: readonly string[],
): string {
  let text = stripSilentStreamTokens(rawBlockText);
  if (!text) return "";
  if (settledReplyTexts.length === 0) return text;

  const normalizedSettled = settledReplyTexts
    .map((item) => stripSilentStreamTokens(item))
    .filter(Boolean)
    .map((raw) => ({ raw, oneLine: collapseOneLine(raw) }));
  if (normalizedSettled.length === 0) return text;

  let changed = true;
  while (changed && text) {
    changed = false;
    const currentOneLine = collapseOneLine(text);
    for (const item of normalizedSettled) {
      if (item.oneLine === currentOneLine) {
        return "";
      }
      if (item.raw.length >= 20 && text.startsWith(item.raw)) {
        text = stripSilentStreamTokens(text.slice(item.raw.length));
        if (!text) return "";
        changed = true;
        break;
      }
    }
  }
  return text;
}

export function isInternalMcpHousekeepingText(text: string): boolean {
  const trimmed = String(text || "").trim();
  if (!trimmed) return true;
  if (
    /^(?:已通过\s*`?cccc_message_(?:reply|send)`?\s*)?(?:已回复用户消息|已回复消息|已向用户回复|已完成回复|已发送回复|已将.*回复(?:给)?用户)/i.test(
      trimmed,
    )
  ) {
    return true;
  }
  if (
    /^(?:replied to (?:the )?user(?: message)?|sent (?:the )?reply via `?(?:cccc_message_reply|cccc_message_send)`?)/i.test(
      trimmed,
    )
  ) {
    return true;
  }
  if (
    /\b[0-9a-f]{24,32}\b/i.test(trimmed) &&
    /(回复事件|用户消息|cccc_message_reply|cccc_message_send|event_id|reply_to)/i.test(trimmed)
  ) {
    return true;
  }
  return false;
}

export function isInternalReplyToolActivity(item: StreamingActivity): boolean {
  const raw = `${item.tool_name || ""} ${item.summary || ""}`.toLowerCase();
  return /cccc_message_(?:reply|send)|cccc_inbox_read|cccc_bootstrap/.test(raw);
}

export function isPureThinkingActivity(item: StreamingActivity): boolean {
  const kind = String(item.kind || "")
    .trim()
    .toLowerCase();
  const rawType = String(item.raw_item_type || "")
    .trim()
    .toLowerCase();
  const hasToolTarget = Boolean(
    String(item.tool_name || "").trim() ||
    String(item.command || "").trim() ||
    String(item.query || "").trim() ||
    (Array.isArray(item.file_paths) && item.file_paths.length > 0),
  );
  if (hasToolTarget) return false;
  return kind === "thinking" || rawType === "reasoning";
}

function isHumanSenderId(raw: unknown): boolean {
  const id = String(raw || "")
    .trim()
    .toLowerCase();
  return id === "user" || id === "@user" || id.startsWith("user:");
}

function parseIsoMs(value: string | undefined | null): number | null {
  const raw = String(value || "").trim();
  if (!raw) return null;
  const ms = Date.parse(raw);
  return Number.isFinite(ms) ? ms : null;
}

export function collectSettledActorRepliesForLiveSession(args: {
  messages: LedgerEvent[];
  actorId: string;
  actorById: ReadonlyMap<string, Actor>;
  effectiveTurnUserIndex: number;
  sessionPendingEventId: string;
  earliestSessionTsMs: number | null;
}): string[] {
  const {
    messages,
    actorId,
    actorById,
    effectiveTurnUserIndex,
    sessionPendingEventId,
    earliestSessionTsMs,
  } = args;
  let pendingIdx = -1;
  if (sessionPendingEventId) {
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      if (String(messages[i]?.id || "").trim() === sessionPendingEventId) {
        pendingIdx = i;
        break;
      }
    }
  }
  const results: string[] = [];
  let capturedLatestLongReply = false;
  const minScan = Math.max(0, messages.length - 40);
  for (let i = messages.length - 1; i >= minScan; i -= 1) {
    const ev = messages[i];
    if (String(ev.kind || "") !== "chat.message" || ev._streaming) continue;
    if (String(ev.by || "").trim() !== actorId) continue;
    const data = ev.data as ChatMessageData | undefined;
    const cleaned = stripSilentStreamTokens(data?.text);
    if (!cleaned) continue;
    const recipients = Array.isArray(data?.to)
      ? data.to.map((item) => String(item || "").trim()).filter(Boolean)
      : [];
    const onlyPeerTargets =
      recipients.length > 0 &&
      !recipients.some((target) => isHumanSenderId(target) || target === "@all") &&
      recipients.every((target) => actorById.has(target));
    if (onlyPeerTargets) continue;

    const afterTurnUser = effectiveTurnUserIndex >= 0 && i > effectiveTurnUserIndex;
    const afterPendingAnchor = pendingIdx >= 0 && i > pendingIdx;
    const msgTsMs = parseIsoMs(ev.ts);
    const duringLiveSession =
      earliestSessionTsMs !== null && msgTsMs !== null && msgTsMs >= earliestSessionTsMs - 2000;
    const isLatestSubstantiveReply = !capturedLatestLongReply && cleaned.length >= 20;
    if (cleaned.length >= 20) capturedLatestLongReply = true;

    if (afterTurnUser || afterPendingAnchor || duringLiveSession || isLatestSubstantiveReply) {
      results.push(cleaned);
    }
  }
  return results.reverse();
}

function skipLeadingSpaces(input: string, from: number): number {
  let i = from;
  while (i < input.length && (input[i] === " " || input[i] === "\t" || input[i] === "\r")) {
    i += 1;
  }
  return i;
}

/**
 * 在引号与转义安全的前提下读取下一个 shell 词元或顶层控制分隔符（`\n`、`;`、`&&`）。
 */
function readNextShellUnit(
  input: string,
  from: number,
):
  | { kind: "eof" }
  | { kind: "sep"; nextIndex: number }
  | { kind: "token"; token: string; startIndex: number; nextIndex: number } {
  const start = skipLeadingSpaces(input, from);
  if (start >= input.length) return { kind: "eof" };

  const ch = input[start];
  if (ch === "\n" || ch === ";") {
    let next = start + 1;
    while (next < input.length && /[\s;]/.test(input[next])) next += 1;
    return { kind: "sep", nextIndex: next };
  }
  if (ch === "&" && input[start + 1] === "&") {
    let next = start + 2;
    while (next < input.length && /\s/.test(input[next])) next += 1;
    return { kind: "sep", nextIndex: next };
  }

  let i = start;
  let quote: "'" | '"' | null = null;
  while (i < input.length) {
    const c = input[i];
    if (quote === "'") {
      if (c === "'") quote = null;
      i += 1;
      continue;
    }
    if (quote === '"') {
      if (c === "\\" && i + 1 < input.length) {
        i += 2;
        continue;
      }
      if (c === '"') quote = null;
      i += 1;
      continue;
    }
    if (c === "\\" && i + 1 < input.length) {
      i += 2;
      continue;
    }
    if (c === "'" || c === '"') {
      quote = c;
      i += 1;
      continue;
    }
    if (
      c === " " ||
      c === "\t" ||
      c === "\r" ||
      c === "\n" ||
      c === ";" ||
      (c === "&" && input[i + 1] === "&")
    ) {
      break;
    }
    i += 1;
  }
  return { kind: "token", token: input.slice(start, i), startIndex: start, nextIndex: i };
}

function findFirstTopLevelSeparator(input: string): { sepStart: number; afterSep: number } | null {
  let i = 0;
  let quote: "'" | '"' | null = null;
  while (i < input.length) {
    const c = input[i];
    if (quote === "'") {
      if (c === "'") quote = null;
      i += 1;
      continue;
    }
    if (quote === '"') {
      if (c === "\\" && i + 1 < input.length) {
        i += 2;
        continue;
      }
      if (c === '"') quote = null;
      i += 1;
      continue;
    }
    if (c === "\\" && i + 1 < input.length) {
      i += 2;
      continue;
    }
    if (c === "'" || c === '"') {
      quote = c;
      i += 1;
      continue;
    }
    if (c === "\n" || c === ";") {
      let after = i + 1;
      while (after < input.length && /[\s;]/.test(input[after])) after += 1;
      return { sepStart: i, afterSep: after };
    }
    if (c === "&" && input[i + 1] === "&") {
      let after = i + 2;
      while (after < input.length && /\s/.test(input[after])) after += 1;
      return { sepStart: i, afterSep: after };
    }
    i += 1;
  }
  return null;
}

const ENV_SOURCE_CLAUSE_RE =
  /^(?:source|\.)\s+["']?[^"']*(?:nvm\.sh|\.nvm|\.zshrc|\.bashrc|\.bash_profile|\.zprofile|\.profile|cargo\/env|conda\.sh|activate)\b/i;
const ENV_EVAL_CLAUSE_RE =
  /^eval\s+["']\$\((?:\/[\w./-]*\/)?(?:brew|pyenv|rbenv|fnm|mise|direnv)\s+/i;

function isPureAssignmentClause(clause: string): boolean {
  let cursor = 0;
  let count = 0;
  while (cursor < clause.length) {
    const unit = readNextShellUnit(clause, cursor);
    if (unit.kind === "eof") break;
    if (unit.kind !== "token" || !/^[A-Za-z_][A-Za-z0-9_]*=/.test(unit.token)) {
      return false;
    }
    count += 1;
    cursor = unit.nextIndex;
  }
  return count > 0;
}

function consumeLeadingEnvClause(input: string): string | null {
  const s = input.trim();
  if (!s) return null;

  if (/^export[\s\t]/.test(s)) {
    let cursor = "export".length;
    let sawAssignment = false;
    while (cursor < s.length) {
      const unit = readNextShellUnit(s, cursor);
      if (unit.kind === "eof") return null;
      if (unit.kind === "sep") {
        if (!sawAssignment) return null;
        const rest = s.slice(unit.nextIndex).trim();
        return rest || null;
      }
      if (!sawAssignment && unit.token.startsWith("-")) {
        // `export -p` 等查询标志不视为样板前缀。
        return null;
      }
      if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(unit.token)) {
        sawAssignment = true;
        cursor = unit.nextIndex;
        continue;
      }
      if (sawAssignment) {
        // 全大写环境变量名允许继续作为同一条 `export PATH=... EXTRA_VAR` 的导出项；
        // 其他非赋值词元（例如多行脚本换行被后端压成空格后的 `sso-skill`、`git`、`npm` 等）即为真实命令起点。
        if (/^[A-Z_][A-Z0-9_]*$/.test(unit.token)) {
          cursor = unit.nextIndex;
          continue;
        }
        const rest = s.slice(unit.startIndex).trim();
        return rest || null;
      }
      return null;
    }
    return null;
  }

  const sep = findFirstTopLevelSeparator(s);
  if (!sep) return null;
  const head = s.slice(0, sep.sepStart).trim();
  const rest = s.slice(sep.afterSep).trim();
  if (!head || !rest) return null;

  if (
    ENV_SOURCE_CLAUSE_RE.test(head) ||
    ENV_EVAL_CLAUSE_RE.test(head) ||
    isPureAssignmentClause(head)
  ) {
    return rest;
  }
  return null;
}

export function stripShellEnvSetupPrefix(rawCommand: string | undefined | null): string {
  const original = String(rawCommand || "").trim();
  if (!original) return "";
  let current = original;
  for (let depth = 0; depth < 6; depth += 1) {
    const next = consumeLeadingEnvClause(current);
    if (!next || next === current) break;
    current = next;
  }
  return current || original;
}
