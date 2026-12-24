import { memo, useEffect, useState } from "react";
import { Check, ChevronDown, ChevronRight, Circle, ListChecks, Terminal, Wrench } from "lucide-react";
import { useTranslation } from "react-i18next";

import { ActorAvatar } from "../../components/ActorAvatar";
import { ActorAcpControls } from "../../components/headless/ActorAcpControls";
import { classNames } from "../../utils/classNames";
import {
  formatElapsedSeconds,
  type InlineDelegationRow,
  type InlineLiveActorTurn,
  type InlineLiveTurnModel,
} from "./inlineLiveTurnModel";

type InlineLiveTurnProps = {
  groupId: string;
  model: InlineLiveTurnModel;
  isDark: boolean;
  readOnly?: boolean;
  onOpenRuntimeActor: (actorId: string) => void;
};

function statusTextForTurn(
  turn: InlineLiveActorTurn,
  t: (key: string, opts?: Record<string, unknown>) => string,
): string {
  if (turn.statusLine) return turn.statusLine;
  switch (turn.statusKey) {
    case "thinking":
      return t("inlineLive.statusThinking", { defaultValue: "正在思考…" });
    case "queued":
      return t("inlineLive.statusQueued", { defaultValue: "排队等待处理" });
    case "waiting":
      return t("inlineLive.statusWaiting", { defaultValue: "等待输入或确认" });
    case "error":
      return t("inlineLive.statusError", { defaultValue: "运行遇到异常，可查看终端" });
    case "ptyPermission":
      return t("inlineLive.statusPtyPermission", { defaultValue: "等待终端权限确认" });
    case "ptyAuth":
      return t("inlineLive.statusPtyAuth", { defaultValue: "等待终端登录授权" });
    case "ptyQuestion":
      return t("inlineLive.statusPtyQuestion", { defaultValue: "等待终端输入" });
    case "ptyWorking":
      return t("inlineLive.statusPtyWorking", { defaultValue: "正在终端执行中…" });
    case "working":
    default:
      return t("inlineLive.statusWorking", { defaultValue: "正在处理…" });
  }
}

function phaseLabel(
  phase: InlineLiveActorTurn["phase"],
  t: (key: string, opts?: Record<string, unknown>) => string,
): string {
  switch (phase) {
    case "thinking":
      return t("inlineLive.thinking", { defaultValue: "已思考" });
    case "queued":
      return t("inlineLive.queued", { defaultValue: "排队中" });
    case "waiting":
      return t("inlineLive.waiting", { defaultValue: "等待确认" });
    case "error":
      return t("inlineLive.error", { defaultValue: "运行异常" });
    case "working":
    default:
      return t("inlineLive.working", { defaultValue: "处理中" });
  }
}

function DelegationInlineRow({ row, isDark }: { row: InlineDelegationRow; isDark: boolean }) {
  const [expanded, setExpanded] = useState(false);
  const { t } = useTranslation("chat");
  const isDone = row.status === "completed";
  return (
    <div className="my-1" data-inline-delegation={row.actorId}>
      <button
        type="button"
        onClick={() => setExpanded((prev) => !prev)}
        className="group flex w-full items-start gap-2 rounded-lg px-2 py-1 text-left text-[12.5px] leading-5 text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--glass-bg-hover)]"
      >
        <span className="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center text-[var(--color-text-tertiary)]">
          {isDone ? (
            <Check className="h-3.5 w-3.5 text-[var(--color-text-primary)]" strokeWidth={2} />
          ) : (
            <ActorAvatar
              runtime={row.runtime}
              title={row.actorLabel}
              isDark={isDark}
              sizeClassName="h-4 w-4"
              textClassName="text-[9px]"
            />
          )}
        </span>
        <span className="min-w-0 flex-1 truncate">
          <span className="font-medium text-[var(--color-text-primary)]">
            {isDone
              ? t("inlineLive.delegationDone", {
                  name: row.actorLabel,
                  defaultValue: `${row.actorLabel} 已完成`,
                })
              : t("inlineLive.delegationSent", {
                  name: row.actorLabel,
                  defaultValue: `已派发 ${row.actorLabel}`,
                })}
          </span>
          <span className="ml-1.5 text-[var(--color-text-tertiary)]">{row.summary}</span>
        </span>
        <span className="mt-0.5 shrink-0 text-[var(--color-text-tertiary)] opacity-70 group-hover:opacity-100">
          {expanded ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
        </span>
      </button>
      {expanded && (
        <div className="ml-6 mt-1 border-l border-[var(--color-border-secondary)] pl-3 text-xs leading-5 whitespace-pre-wrap text-[var(--color-text-secondary)]">
          {row.fullText}
        </div>
      )}
    </div>
  );
}

function ActorLiveTurnBlock({
  groupId,
  turn,
  nowMs,
  isDark,
  showActorHeading,
  readOnly,
  onOpenRuntimeActor,
}: {
  groupId: string;
  turn: InlineLiveActorTurn;
  nowMs: number;
  isDark: boolean;
  showActorHeading: boolean;
  readOnly?: boolean;
  onOpenRuntimeActor: (actorId: string) => void;
}) {
  const { t } = useTranslation("chat");
  const [toolsExpanded, setToolsExpanded] = useState(false);
  const [thoughtExpanded, setThoughtExpanded] = useState(false);
  const elapsed = formatElapsedSeconds(turn.startedAtMs, nowMs);
  const completedCount = turn.completedTools.length;
  const completedPlanCount = turn.planSteps.filter((step) => step.status === "completed").length;

  return (
    <div
      className="space-y-2 py-2"
      data-inline-live-actor={turn.actorId}
      data-inline-live-mode={turn.mode}
    >
      {/* Phase + elapsed header (flat monochrome typography + Orca-style shimmer sweep) */}
      <div className="flex items-center gap-2 text-xs text-[var(--color-text-tertiary)]">
        <span
          aria-hidden="true"
          className={classNames(
            "inline-block h-2.5 w-2.5 shrink-0 rounded-full border-[1.5px] border-[var(--color-text-secondary)] border-t-transparent",
            turn.phase === "error" ? "border-t-current opacity-60" : "animate-spin",
          )}
        />
        {showActorHeading && (
          <span className="inline-flex items-center gap-1.5 font-medium text-[var(--color-text-secondary)]">
            <ActorAvatar
              runtime={turn.runtime}
              title={turn.actorLabel}
              isDark={isDark}
              sizeClassName="h-4 w-4"
              textClassName="text-[9px]"
            />
            <span>{turn.actorLabel}</span>
          </span>
        )}
        <span
          className={classNames(
            "tabular-nums font-medium",
            turn.phase !== "error" && "workbench-shimmer",
          )}
        >
          {phaseLabel(turn.phase, t)}
          {elapsed ? ` ${elapsed}` : ""}
        </span>
        {turn.needsTerminalFallback && (
          <button
            type="button"
            onClick={() => onOpenRuntimeActor(turn.actorId)}
            className="ml-auto inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[11.5px] text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--glass-bg-hover)] hover:text-[var(--color-text-primary)]"
          >
            <Terminal className="h-3 w-3" />
            <span>{t("inlineLive.openTerminal", { defaultValue: "查看终端" })}</span>
          </button>
        )}
      </div>

      {/* Native ACP plan checklist (plan sessionUpdate) */}
      {turn.planSteps.length > 0 && (
        <div
          className="ml-4 rounded-lg border border-[var(--color-border-secondary)]/70 bg-[var(--color-bg-secondary)]/45 px-3 py-2 text-xs"
          data-inline-live-plan
        >
          <div className="mb-1.5 flex items-center gap-1.5 font-medium text-[var(--color-text-secondary)]">
            <ListChecks className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-tertiary)]" />
            <span>
              {t("inlineLive.planProgress", {
                done: completedPlanCount,
                total: turn.planSteps.length,
                defaultValue: `执行计划 · ${completedPlanCount}/${turn.planSteps.length}`,
              })}
            </span>
          </div>
          <ul className="space-y-1">
            {turn.planSteps.map((step, idx) => (
              <li
                key={`${idx}:${step.content}`}
                className="flex items-start gap-2 leading-5"
                data-inline-plan-status={step.status}
              >
                <span className="mt-1 flex h-3.5 w-3.5 shrink-0 items-center justify-center">
                  {step.status === "completed" ? (
                    <Check className="h-3 w-3 text-[var(--color-text-primary)]" strokeWidth={2.2} />
                  ) : step.status === "in_progress" ? (
                    <span className="inline-block h-2 w-2 rounded-full bg-[var(--color-text-primary)] animate-pulse" />
                  ) : (
                    <Circle className="h-2.5 w-2.5 text-[var(--color-text-tertiary)] opacity-60" />
                  )}
                </span>
                <span
                  className={classNames(
                    "min-w-0 flex-1 break-words",
                    step.status === "completed"
                      ? "text-[var(--color-text-tertiary)] line-through decoration-[var(--color-border-primary)]"
                      : step.status === "in_progress"
                        ? "font-medium text-[var(--color-text-primary)] workbench-shimmer"
                        : "text-[var(--color-text-secondary)]",
                  )}
                >
                  {step.content}
                </span>
              </li>
            ))}
          </ul>
        </div>
      )}

      {/* Native ACP reasoning/thought stream (compact collapsible line by default) */}
      {turn.thoughtText && (
        <div className="ml-4" data-inline-live-thought>
          <button
            type="button"
            onClick={() => setThoughtExpanded((prev) => !prev)}
            className="inline-flex max-w-full items-center gap-1 rounded-md px-1.5 py-0.5 text-xs text-[var(--color-text-tertiary)] transition-colors hover:bg-[var(--glass-bg-hover)] hover:text-[var(--color-text-secondary)]"
          >
            <span className="truncate">
              {thoughtExpanded
                ? t("inlineLive.thoughtHide", { defaultValue: "收起思考过程" })
                : turn.thoughtText.replace(/\s+/g, " ").slice(0, 72)}
            </span>
            {thoughtExpanded ? (
              <ChevronDown className="h-3 w-3 shrink-0" />
            ) : (
              <ChevronRight className="h-3 w-3 shrink-0" />
            )}
          </button>
          {thoughtExpanded && (
            <div className="mt-1 ml-1 border-l border-[var(--color-border-secondary)] pl-3 text-xs leading-5 whitespace-pre-wrap text-[var(--color-text-secondary)]">
              {turn.thoughtText}
            </div>
          )}
        </div>
      )}

      {/* Flat unbubbled commentary / streaming narrative */}
      {turn.narrativeBlocks.map((block) => (
        <div
          key={block.id}
          className="text-[13.5px] leading-[1.65] whitespace-pre-wrap break-words text-[var(--color-text-primary)]"
        >
          {block.text}
          {block.live && (
            <span
              aria-hidden="true"
              className="ml-1 inline-block h-3.5 w-1.5 animate-pulse align-middle bg-[var(--color-text-secondary)]"
            />
          )}
        </div>
      ))}

      {/* Collapsible merged tool steps row */}
      {completedCount > 0 && (
        <div data-inline-live-tools>
          <button
            type="button"
            onClick={() => setToolsExpanded((prev) => !prev)}
            className="inline-flex max-w-full items-center gap-1.5 rounded-md px-1.5 py-0.5 text-xs text-[var(--color-text-tertiary)] transition-colors hover:bg-[var(--glass-bg-hover)] hover:text-[var(--color-text-secondary)]"
          >
            <Wrench className="h-3 w-3 shrink-0" />
            <span className="truncate">
              {completedCount === 1
                ? turn.completedTools[0].summary
                : t("inlineLive.completedSteps", {
                    count: completedCount,
                    latest: turn.completedTools[completedCount - 1].summary,
                    defaultValue: `已完成 ${completedCount} 项步骤 · ${turn.completedTools[completedCount - 1].summary}`,
                  })}
            </span>
            {toolsExpanded ? (
              <ChevronDown className="h-3 w-3 shrink-0" />
            ) : (
              <ChevronRight className="h-3 w-3 shrink-0" />
            )}
          </button>
          {toolsExpanded && (
            <ul className="mt-1.5 ml-2 space-y-1 border-l border-[var(--color-border-secondary)] pl-3 text-xs text-[var(--color-text-secondary)]">
              {turn.completedTools.map((step) => (
                <li key={step.id} className="leading-5">
                  <span className="text-[var(--color-text-primary)]">{step.summary}</span>
                  {step.detail && step.detail !== step.summary && (
                    <span className="ml-1.5 text-[var(--color-text-tertiary)]">{step.detail}</span>
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}

      {/* Active pulsing action line (structured active tool or fallback when no plan/thought/narrative yet) */}
      {(turn.activeTool ||
        (turn.narrativeBlocks.length === 0 &&
          turn.planSteps.length === 0 &&
          !turn.thoughtText)) && (
        <div
          className="workbench-enter flex items-center gap-2 pl-4 text-xs text-[var(--color-text-secondary)]"
          data-inline-live-active-step
        >
          <span className={classNames("truncate", turn.phase !== "error" && "workbench-shimmer")}>
            {turn.activeTool ? turn.activeTool.summary : statusTextForTurn(turn, t)}
          </span>
        </div>
      )}

      {/* Inline ACP permission / interaction confirmation when blocked */}
      {turn.mode === "structured" && !readOnly && (
        <ActorAcpControls
          groupId={groupId}
          actorId={turn.actorId}
          visible
          readOnly={readOnly}
          permissionsOnly
        />
      )}
    </div>
  );
}

export const InlineLiveTurn = memo(function InlineLiveTurn({
  groupId,
  model,
  isDark,
  readOnly,
  onOpenRuntimeActor,
}: InlineLiveTurnProps) {
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    if (model.activeCount <= 0) return;
    setNowMs(Date.now());
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [model.activeCount]);

  if (model.activeCount <= 0) return null;

  const showActorHeading = model.turns.length > 1;

  return (
    <section
      className="workbench-enter chat-reading-width mt-2 mb-3 border-t border-[var(--color-border-secondary)]/60 pt-2"
      aria-live="polite"
      data-inline-live-turn
    >
      {model.turns.map((turn, index) => (
        <div
          key={turn.actorId}
          className={index > 0 ? "border-t border-[var(--color-border-secondary)]/40 pt-2" : undefined}
        >
          <ActorLiveTurnBlock
            groupId={groupId}
            turn={turn}
            nowMs={nowMs}
            isDark={isDark}
            showActorHeading={showActorHeading}
            readOnly={readOnly}
            onOpenRuntimeActor={onOpenRuntimeActor}
          />
        </div>
      ))}
      {model.delegations.length > 0 && (
        <div className="mt-1 space-y-0.5" data-inline-live-delegations>
          {model.delegations.map((row) => (
            <DelegationInlineRow key={row.id} row={row} isDark={isDark} />
          ))}
        </div>
      )}
    </section>
  );
});
