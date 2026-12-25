import { memo, useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { StreamingActivity } from "../../types";

function cleanStep(value: string | undefined): string {
  return String(value || "")
    .replace(/\s+/g, " ")
    .trim();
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
  const items = Array.isArray(activities)
    ? activities.filter(
        (item) =>
          item &&
          item.kind !== "plan" &&
          !isInternalReplyTool(item) &&
          cleanStep(item.summary || item.tool_name),
      )
    : [];
  if (items.length === 0) return null;

  const uniqueLabels: string[] = [];
  for (const item of items) {
    const label = cleanStep(item.summary || item.tool_name);
    if (label && !uniqueLabels.includes(label)) {
      uniqueLabels.push(label.length > 26 ? `${label.slice(0, 25)}…` : label);
    }
    if (uniqueLabels.length >= 3) break;
  }
  const duration = formatDurationSeconds(items, messageTs);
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
          {items.map((item) => (
            <li key={item.id} className="leading-5">
              <span>{cleanStep(item.summary || item.tool_name)}</span>
              {item.command && (
                <span className="ml-1.5 font-mono text-[11px] text-[var(--color-text-tertiary)]">
                  {cleanStep(item.command)}
                </span>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
});
