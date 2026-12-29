import { memo, useEffect, useMemo, useState } from "react";
import { Check, Circle, ListChecks } from "lucide-react";
import { useTranslation } from "react-i18next";

import { StreamingMarkdownBody } from "../../components/messageBubble/StreamingMarkdownBody";
import { stripSilentStreamTokens } from "../../components/messageBubble/streamSanitizers";
import { SmoothDisclosure } from "../../components/ui/SmoothDisclosure";
import { WorkStepTimeline } from "../../components/messageBubble/WorkStepTimeline";
import {
  buildWorkTimelineStepFromActivity,
  collapseRepeatedReadSteps,
  type WorkTimelineStep,
  type WorkTimelineTranslator,
} from "../../components/messageBubble/workRhythmModel";
import type { ChetLiveActivity, ChetLivePlanEntry, ChetLiveTurn } from "../../services/api/chet";
import type { StreamingActivity } from "../../types";
import { classNames } from "../../utils/classNames";
import { ChetHead } from "./ChetHead";
import { useChetName } from "./chetScope";
import type { ChetRequestState } from "./chetTimeline";

const RHYTHM_BAR_HEIGHTS = [5, 9, 12, 8, 10, 5];
const LIVE_TIMELINE_PREVIEW_LIMIT = 4;
const COMPACT_PLAN_STEP_LIMIT = 4;

function formatElapsed(createdAt: string, nowMs: number): string {
  const startMs = Date.parse(String(createdAt || ""));
  if (!Number.isFinite(startMs)) return "";
  const elapsedSec = Math.max(0, Math.floor((nowMs - startMs) / 1000));
  if (elapsedSec < 60) return `${elapsedSec}s`;
  const mins = Math.floor(elapsedSec / 60);
  const secs = elapsedSec % 60;
  return `${mins}m ${secs}s`;
}

function isRunningActivityStatus(status: string): boolean {
  const normalized = String(status || "")
    .trim()
    .toLowerCase();
  return normalized === "started" || normalized === "running" || normalized === "updated";
}

function toStreamingActivity(activity: ChetLiveActivity): StreamingActivity {
  return {
    id: activity.activity_id,
    kind: activity.kind,
    status: activity.status,
    summary: activity.summary,
    tool_name: activity.tool_name,
    raw_item_type: activity.raw_item_type,
    command: activity.command,
    detail: activity.detail,
    ts: activity.ts,
    file_paths: activity.file_paths,
    query: activity.query,
    output_preview: activity.output_preview,
    diff_added: activity.diff_added,
    diff_removed: activity.diff_removed,
  };
}

function extractLatestPlanEntries(activities: readonly ChetLiveActivity[]): ChetLivePlanEntry[] {
  for (let i = activities.length - 1; i >= 0; i -= 1) {
    const item = activities[i];
    if (item.kind === "plan" && item.plan_entries && item.plan_entries.length > 0) {
      return item.plan_entries;
    }
  }
  return [];
}

/**
 * Chet 活跃回合的实时律动行与思考/工具/计划/流式正文展示块。
 * - 当 `live` 为空或旧后端不支持时，呈现极简律动状态行（与原 `StateLine` 一致）；
 * - 当 `live` 到达时原地升级，复用工作组 `WorkStepTimeline` + `StreamingMarkdownBody`；
 * - 模型未输出思考内容时不留空「思考」条，仅展示工具步骤与流式正文；
 * - 与落盘 `ChetBlock` 保持完全同几何 `.lcd-row`，回合完成切换正式回复时 0px 跳动。
 */
export const ChetLiveTurnBlock = memo(function ChetLiveTurnBlock({
  live = null,
  state,
  dot,
  fallbackLabel,
  createdAt,
  isDark,
  resultIds,
}: {
  live?: ChetLiveTurn | null;
  state: ChetRequestState;
  dot: string;
  fallbackLabel: string;
  createdAt: string;
  isDark: boolean;
  resultIds?: string;
}) {
  const { t } = useTranslation("chat");
  const chetName = useChetName();
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [planExpanded, setPlanExpanded] = useState(false);

  useEffect(() => {
    setNowMs(Date.now());
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);

  const translator = useMemo<WorkTimelineTranslator>(
    () => ({
      toolLabel: (key, fallback) => t(`workRhythm.tools.${key}`, { defaultValue: fallback }),
      verbLabel: (verbKey, fallback) =>
        t(`workRhythm.verbs.${verbKey}`, { defaultValue: fallback }),
      failedLabel: (label) =>
        t("workRhythm.failedPrefix", { label, defaultValue: `Failed: ${label}` }),
    }),
    [t],
  );

  const trimmedThinking = stripSilentStreamTokens(live?.thinking);
  const trimmedText = stripSilentStreamTokens(live?.text);
  const planEntries = useMemo(
    () => (live ? extractLatestPlanEntries(live.activities) : []),
    [live],
  );

  const { timelineSteps, activeToolStep } = useMemo(() => {
    if (!live) return { timelineSteps: [] as WorkTimelineStep[], activeToolStep: null };
    const rawToolActivities = live.activities.filter((item) => item.kind !== "plan");
    let runningStep: WorkTimelineStep | null = null;
    const mappedTools = rawToolActivities.map((item) => {
      const running = isRunningActivityStatus(item.status);
      const step = buildWorkTimelineStepFromActivity(toStreamingActivity(item), translator, {
        isLive: running,
      });
      if (running) runningStep = step;
      return step;
    });

    const combined: WorkTimelineStep[] = [];
    if (trimmedThinking) {
      const thinkingDetail = live.thinking_truncated ? `…\n${trimmedThinking}` : trimmedThinking;
      const thinkingIsLive = !runningStep && !trimmedText;
      combined.push(
        buildWorkTimelineStepFromActivity(
          {
            id: `${live.turn_id}:thinking`,
            kind: "thinking",
            status: thinkingIsLive ? "started" : "completed",
            summary: thinkingDetail,
            detail: thinkingDetail,
          },
          translator,
          { isLive: thinkingIsLive },
        ),
      );
    }
    combined.push(...mappedTools);
    return {
      timelineSteps: collapseRepeatedReadSteps(combined),
      activeToolStep: runningStep as WorkTimelineStep | null,
    };
  }, [live, translator, trimmedText, trimmedThinking]);

  const activePlanEntry = useMemo(
    () => planEntries.find((entry) => entry.status === "in_progress") ?? null,
    [planEntries],
  );

  const headline = useMemo(() => {
    if (activeToolStep) {
      return activeToolStep.target
        ? `${activeToolStep.verb} ${activeToolStep.target}`
        : activeToolStep.verb;
    }
    if (activePlanEntry) return activePlanEntry.content;
    if (trimmedText) {
      return t("inlineLive.responding", { defaultValue: "Responding" });
    }
    if (trimmedThinking) {
      return t("inlineLive.statusThinking", { defaultValue: "Thinking" });
    }
    return fallbackLabel;
  }, [activePlanEntry, activeToolStep, fallbackLabel, t, trimmedText, trimmedThinking]);

  const completedPlanCount = useMemo(
    () => planEntries.filter((entry) => entry.status === "completed").length,
    [planEntries],
  );
  const canCompactPlan = planEntries.length > COMPACT_PLAN_STEP_LIMIT;
  const visiblePlanEntries = useMemo(() => {
    if (!canCompactPlan || planExpanded) return planEntries;
    const activeIdx = planEntries.findIndex((entry) => entry.status === "in_progress");
    const pivot = activeIdx >= 0 ? activeIdx : Math.max(0, completedPlanCount - 1);
    const start = Math.max(0, Math.min(pivot - 1, planEntries.length - 3));
    return planEntries.slice(start, start + 3);
  }, [canCompactPlan, completedPlanCount, planEntries, planExpanded]);

  const elapsed = formatElapsed(createdAt, nowMs);
  const isWorkingMotion = state === "working" || state === "preparing";
  const isWaitingAttention = state === "waiting";
  const hasStreamBody = timelineSteps.length > 0 || planEntries.length > 0 || Boolean(trimmedText);

  return (
    <div
      className="message-row lcd-row group"
      role="status"
      data-lcd-row
      data-inline-live-actor="chet"
      data-chet-live-turn={live?.turn_id}
      data-chet-side="from-chet"
      data-chet-queued-indicator={state === "queued" ? "true" : undefined}
      data-chet-viewable={resultIds ? "true" : undefined}
      data-chet-result-ids={resultIds}
    >
      <div className="lcd-row-head">
        <span className="lcd-row-who">
          <span
            aria-hidden="true"
            className="lcd-tile inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-[var(--glass-tab-bg)] ring-1 ring-black/[0.06] dark:ring-white/[0.08]"
          >
            <ChetHead
              size={16}
              working={isWorkingMotion || state === "queued" || state === "sending"}
              className="h-3.5 w-3.5"
            />
          </span>
          <span className="lcd-row-name">{chetName}</span>
        </span>
      </div>

      <div className="lcd-row-body">
        <div className="lcd-row-content">
          <div className={hasStreamBody ? "mb-1.5" : undefined} data-inline-live-rhythm>
            <div className="inline-flex min-h-6 max-w-full items-center gap-2 py-0.5 text-[12px] leading-4">
              <span
                aria-hidden="true"
                data-status-dot={dot}
                data-status-motion={isWorkingMotion ? "working" : undefined}
                className={classNames(
                  "inline-flex h-3 shrink-0 items-center gap-[2px]",
                  isWaitingAttention
                    ? "workbench-rhythm-live text-amber-600/85 dark:text-amber-400/85"
                    : "workbench-rhythm-bars workbench-rhythm-live",
                )}
              >
                {RHYTHM_BAR_HEIGHTS.map((h, index) => (
                  <i
                    key={index}
                    className="block w-[2px] rounded-full bg-current"
                    style={{ height: `${h}px` }}
                  />
                ))}
              </span>
              <span
                className={classNames(
                  "min-w-0 truncate",
                  isWaitingAttention
                    ? "font-medium text-amber-700 dark:text-amber-300"
                    : "workbench-live-shimmer font-medium",
                )}
              >
                {headline}
              </span>
              {elapsed ? (
                <span
                  className="inline-flex shrink-0 items-center gap-1.5 text-[11.5px] tabular-nums text-[var(--color-text-tertiary)]"
                  data-inline-live-elapsed
                >
                  <span aria-hidden="true" className="opacity-50">
                    ·
                  </span>
                  <span>{elapsed}</span>
                </span>
              ) : null}
            </div>
          </div>

          <SmoothDisclosure
            open={timelineSteps.length > 0 && Boolean(live)}
            className={classNames(
              "duration-[200ms]",
              timelineSteps.length > 0 && Boolean(live) ? "mb-2" : "mb-0",
            )}
          >
            {timelineSteps.length > 0 && live ? (
              <div data-chet-live-steps>
                <WorkStepTimeline
                  steps={timelineSteps}
                  previewLimit={LIVE_TIMELINE_PREVIEW_LIMIT}
                  disclosurePrefix={`chet:${live.turn_id}`}
                  live
                />
              </div>
            ) : null}
          </SmoothDisclosure>

          {planEntries.length > 0 ? (
            <div
              className="mb-2 ml-1 border-l-[1.5px] border-[var(--color-border-secondary)] pl-2.5 text-xs"
              data-chet-live-plan
            >
              <div className="mb-1 flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--color-text-secondary)]">
                <ListChecks className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-tertiary)]" />
                <span className="tabular-nums">
                  {t("inlineLive.planProgress", {
                    done: completedPlanCount,
                    total: planEntries.length,
                    defaultValue: `Plan · ${completedPlanCount}/${planEntries.length}`,
                  })}
                </span>
                {canCompactPlan ? (
                  <button
                    type="button"
                    onClick={() => setPlanExpanded((prev) => !prev)}
                    className="ml-1 text-[11px] font-normal text-[var(--color-text-tertiary)] transition-colors hover:text-[var(--color-text-primary)]"
                  >
                    {planExpanded
                      ? t("inlineLive.collapseSteps", { defaultValue: "Collapse" })
                      : t("inlineLive.showAllSteps", {
                          count: planEntries.length,
                          defaultValue: `Show all (${planEntries.length})`,
                        })}
                  </button>
                ) : null}
              </div>
              <ul className="space-y-1">
                {visiblePlanEntries.map((entry, idx) => (
                  <li
                    key={`${idx}:${entry.content}`}
                    className="flex items-start gap-2 leading-5"
                    data-inline-plan-status={entry.status}
                  >
                    <span className="mt-1 flex h-3.5 w-3.5 shrink-0 items-center justify-center">
                      {entry.status === "completed" ? (
                        <Check
                          className="h-3 w-3 text-[var(--color-text-primary)]"
                          strokeWidth={2.2}
                        />
                      ) : entry.status === "in_progress" ? (
                        <span className="inline-block h-2 w-2 rounded-full bg-[var(--color-text-primary)]" />
                      ) : (
                        <Circle className="h-2.5 w-2.5 text-[var(--color-text-tertiary)] opacity-60" />
                      )}
                    </span>
                    <span
                      className={classNames(
                        "min-w-0 flex-1 break-words",
                        entry.status === "completed"
                          ? "text-[var(--color-text-tertiary)] line-through decoration-[var(--color-border-primary)]"
                          : entry.status === "in_progress"
                            ? "font-medium text-[var(--color-text-primary)]"
                            : "text-[var(--color-text-secondary)]",
                      )}
                    >
                      {entry.content}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          ) : null}

          {trimmedText && live ? (
            <div data-chet-live-text>
              <StreamingMarkdownBody content={trimmedText} isDark={isDark} />
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
});
