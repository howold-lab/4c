import { memo, useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { StreamingActivity } from "../../types";

const CCCC_MCP_TOOL_LABELS: Record<string, string> = {
  actor: "查看成员",
  actor_notes: "成员备注",
  agent_state: "更新状态",
  backlog: "更新待办池",
  capability_search: "检索能力",
  capability_use: "加载能力",
  connect: "跨群连接",
  context_get: "读取上下文",
  coordination: "同步协调",
  debug: "诊断状态",
  file: "读取文件",
  file_send: "发送附件",
  group: "工作组信息",
  help: "查阅协议",
  message_deliver: "消息投递",
  message_history: "历史消息",
  presentation: "更新看板",
  repo: "代码仓库",
  runtime_list: "运行时检测",
  task: "更新任务板",
  terminal: "查看终端",
  tracker: "状态追踪",
};

function cleanStep(value: string | undefined): { label: string; failed: boolean } {
  const raw = String(value || "")
    .replace(/\s+/g, " ")
    .trim();
  if (!raw) return { label: "", failed: false };
  const failedMatch = /^failed:\s*(.+)$/i.exec(raw);
  const failed = Boolean(failedMatch);
  let body = (failedMatch ? failedMatch[1] : raw).trim();
  body = body.replace(/^run\s+/i, "").trim();

  const ccccMatch = /^(?:mcp__?cccc__?)?cccc_([a-z0-9_]+)$/i.exec(body);
  if (ccccMatch) {
    const key = ccccMatch[1].toLowerCase();
    return { label: CCCC_MCP_TOOL_LABELS[key] || key.replace(/_/g, " "), failed };
  }
  const genericMcp = /^mcp__?([a-z0-9_-]+)__([a-z0-9_-]+)$/i.exec(body);
  if (genericMcp) {
    return { label: `${genericMcp[1]}:${genericMcp[2]}`, failed };
  }
  return { label: body, failed };
}

function isInternalReplyTool(item: StreamingActivity): boolean {
  const raw = `${item.tool_name || ""} ${item.summary || ""}`.toLowerCase();
  return /cccc_message_(?:reply|send)|cccc_inbox_read|cccc_bootstrap/.test(raw);
}

function formatDurationSeconds(activities: StreamingActivity[], messageTs?: string): string {
  const times = activities
    .map((item) => Date.parse(String(item.ts || "")))
    .filter((ms) => Number.isFinite(ms));
  const endMs = messageTs && Number.isFinite(Date.parse(messageTs)) ? Date.parse(messageTs) : null;
  if (times.length === 0) return "";
  const minMs = Math.min(...times);
  const maxMs = Math.max(...times, ...(endMs !== null ? [endMs] : []));
  const sec = Math.max(1, Math.round((maxMs - minMs) / 1000));
  if (sec < 60) return `${sec}s`;
  return `${Math.floor(sec / 60)}m ${sec % 60}s`;
}

/**
 * 2px monochrome "work rhythm bar" (inspired by Cindy & visual baseline v2):
 * folds completed background steps of an AI turn into one quiet horizontal rhythm strip
 * with 6 micro vertical bars, concise step labels, and elapsed time.
 */
export const WorkRhythmBar = memo(function WorkRhythmBar({
  activities,
  messageTs,
}: {
  activities: StreamingActivity[];
  messageTs?: string;
}) {
  const { t } = useTranslation("chat");
  const [expanded, setExpanded] = useState(false);
  const rawItems = Array.isArray(activities)
    ? activities.filter(
        (item) =>
          item &&
          item.kind !== "plan" &&
          !isInternalReplyTool(item) &&
          cleanStep(item.summary || item.tool_name).label,
      )
    : [];
  if (rawItems.length === 0) return null;

  const succeededLabels = new Set<string>();
  const parsedItems = rawItems.map((item) => {
    const parsed = cleanStep(item.summary || item.tool_name);
    if (!parsed.failed) succeededLabels.add(parsed.label);
    return { item, ...parsed };
  });
  // Drop transient failed retries when the same tool subsequently succeeded in the turn.
  const items = parsedItems.filter((entry) => !(entry.failed && succeededLabels.has(entry.label)));

  const uniqueLabels: string[] = [];
  for (const entry of items) {
    const display = entry.failed ? `失败: ${entry.label}` : entry.label;
    if (display && !uniqueLabels.includes(display)) {
      uniqueLabels.push(display.length > 26 ? `${display.slice(0, 25)}…` : display);
    }
    if (uniqueLabels.length >= 3) break;
  }
  const duration = formatDurationSeconds(rawItems, messageTs);
  const durationLabel = duration
    ? t("workRhythm.elapsed", { duration, defaultValue: `用时 ${duration}` })
    : "";
  const summaryLine = [
    ...uniqueLabels,
    ...(items.length > uniqueLabels.length ? [`+${items.length - uniqueLabels.length}`] : []),
    ...(durationLabel ? [durationLabel] : []),
  ].join(" · ");

  // 6 micro 2px vertical rhythm bars whose heights reflect step density.
  const barHeights = [5, 9, 6, 11, 8, 5];

  return (
    <div className="mb-1.5" data-work-rhythm-bar>
      <button
        type="button"
        onClick={() => setExpanded((prev) => !prev)}
        className="group inline-flex max-w-full items-center gap-2 rounded-md py-0.5 text-left text-[11.5px] text-[var(--color-text-tertiary)] transition-colors hover:text-[var(--color-text-secondary)]"
      >
        <span
          aria-hidden="true"
          className="inline-flex h-3 shrink-0 items-end gap-[2px] text-[var(--color-text-tertiary)] opacity-80 group-hover:opacity-100"
        >
          {barHeights.map((h, index) => (
            <i
              key={index}
              className="block w-[2px] rounded-full bg-current"
              style={{ height: `${h}px` }}
            />
          ))}
        </span>
        <span className="min-w-0 truncate tabular-nums">{summaryLine}</span>
        {expanded ? (
          <ChevronDown className="h-3 w-3 shrink-0 opacity-70" />
        ) : (
          <ChevronRight className="h-3 w-3 shrink-0 opacity-0 transition-opacity group-hover:opacity-70" />
        )}
      </button>

      {expanded && (
        <ul className="mt-1 ml-1 space-y-1 border-l border-[var(--color-border-primary)] pl-2.5 text-[11.5px] text-[var(--color-text-secondary)]">
          {items.map(({ item, label, failed }) => (
            <li key={item.id} className="leading-5">
              <span>{failed ? `失败: ${label}` : label}</span>
              {item.command && (
                <span className="ml-1.5 font-mono text-[11px] text-[var(--color-text-tertiary)]">
                  {String(item.command).replace(/\s+/g, " ").trim()}
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
});
