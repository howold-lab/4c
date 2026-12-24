import { useTranslation } from "react-i18next";
import type { SecretaryTaskSummary } from "../../../types";
import { ChevronDownIcon } from "../../../components/Icons";
import { Button } from "../../../components/ui/button";
import { LazyMarkdownRenderer } from "../../../components/LazyMarkdownRenderer";
import { classNames } from "../../../utils/classNames";
import type { SecretaryTasksController } from "./useSecretaryTasks";
import {
  secretaryTaskPhaseBadgeClass,
  secretaryTaskSubject,
  secretaryTaskTime,
} from "./secretaryTaskPresentation";
import { secretaryTaskRunning } from "./secretaryTaskLineModel";

export function SecretaryTaskRow({
  task,
  documentTitle,
  hideKindPrefix = false,
  controller,
  isDark,
  open,
  onShowExecution,
  embedded = false,
}: {
  task: SecretaryTaskSummary;
  documentTitle?: string;
  /** 文档列表内已明确语境，隐藏冗余的「文档 · 」前缀。 */
  hideKindPrefix?: boolean;
  controller: SecretaryTasksController;
  isDark: boolean;
  open?: boolean;
  embedded?: boolean;
  onShowExecution?: (task: SecretaryTaskSummary) => void;
}) {
  const { t, i18n } = useTranslation("settings");
  const { busy, followups, setFollowup, candidate, copyCandidate, act } = controller;
  const running = secretaryTaskRunning(task);
  const terminal = !running && task.cleanup_confirmed && !task.superseded_by && !task.discarded_at;
  const body = (
    <div className={classNames("space-y-2.5 text-xs leading-5", embedded ? "mt-2" : "mt-2 pl-5")}>
      {task.receipt?.status === "needs_user" && (
        <p className="whitespace-pre-wrap break-words text-[var(--color-text-primary)]">
          {task.receipt.output.reply_text}
        </p>
      )}
      {task.receipt?.output.handoff_text && (
        <p className="whitespace-pre-wrap break-words text-[var(--color-text-primary)]">
          {t("voiceSettings.handoffProposal", { target: task.receipt.output.handoff_target })}
          <br />
          {task.receipt.output.handoff_text}
        </p>
      )}
      {task.diagnostic && (
        <p
          data-secretary-diagnostic
          className={classNames(
            "max-h-24 overflow-y-auto whitespace-pre-wrap break-words rounded-lg border px-2.5 py-2 font-mono text-[11px] leading-relaxed scrollbar-subtle",
            task.phase === "failed"
              ? "border-rose-500/15 bg-rose-500/[0.04] text-[var(--color-text-secondary)] dark:border-rose-400/20 dark:bg-rose-500/[0.06]"
              : "border-[var(--glass-border-subtle)] bg-[var(--color-bg-secondary)]/70 text-[var(--color-text-secondary)]",
          )}
        >
          {task.diagnostic}
        </p>
      )}
      {task.projection_error && (
        <p
          role="alert"
          data-status-tone="error"
          className="break-words text-rose-600 dark:text-rose-300"
        >
          {task.projection_error}
        </p>
      )}
      {task.discarded_at && (
        <p className="text-[var(--color-text-muted)]">{t("voiceSettings.sourcesDiscarded")}</p>
      )}
      {!task.cleanup_confirmed && !running && (
        <p className="text-[var(--color-text-muted)]">{t("voiceSettings.cleanupPending")}</p>
      )}
      {terminal && task.phase === "needs_user" && (
        <textarea
          value={followups[task.task_id] || ""}
          onChange={(e) => setFollowup(task.task_id, e.target.value)}
          aria-label={t("voiceSettings.followup")}
          placeholder={t("voiceSettings.followup")}
          maxLength={8000}
          className="glass-input min-h-20 w-full rounded-lg p-3"
        />
      )}
      <div className="flex flex-wrap items-center gap-1.5">
        {running && (
          <Button
            size="sm"
            variant="secondary"
            className="h-7 px-2.5 text-xs"
            disabled={!!busy}
            onClick={() => void act(task, "cancel")}
          >
            {t("voiceSettings.cancelTask")}
          </Button>
        )}
        {terminal && (task.phase !== "done" || !!task.projection_error) && (
          <Button
            size="sm"
            variant="secondary"
            className="h-7 px-2.5 text-xs"
            disabled={!!busy || (task.phase === "needs_user" && !followups[task.task_id]?.trim())}
            onClick={() => void act(task, "retry")}
          >
            {t(
              task.phase === "needs_user"
                ? "voiceSettings.continueTask"
                : task.phase === "done"
                  ? "voiceSettings.syncResult"
                  : "voiceSettings.retryTask",
            )}
          </Button>
        )}
        {!running &&
          task.cleanup_confirmed &&
          task.candidate_available &&
          task.phase !== "done" && (
            <Button
              size="sm"
              variant="secondary"
              className="h-7 px-2.5 text-xs"
              disabled={!!busy}
              onClick={() => void act(task, "candidate")}
            >
              {t("voiceSettings.viewCandidate")}
            </Button>
          )}
        {terminal && task.receipt?.output.handoff_text && (
          <Button
            size="sm"
            variant="secondary"
            className="h-7 px-2.5 text-xs"
            disabled={!!busy || !!task.forwarded_event_id}
            onClick={() => void act(task, "handoff")}
          >
            {t(
              task.forwarded_event_id ? "voiceSettings.forwarded" : "voiceSettings.forwardProposal",
            )}
          </Button>
        )}
        {onShowExecution && (
          <Button
            size="sm"
            variant="ghost"
            className="h-7 px-2 text-xs text-[var(--color-text-secondary)]"
            onClick={() => onShowExecution(task)}
          >
            {t("voiceSettings.viewExecution")}
          </Button>
        )}
      </div>
      {candidate?.taskId === task.task_id && (
        <div className="min-w-0 rounded-lg border border-[var(--glass-border-subtle)] bg-[var(--color-bg-secondary)]/50 p-3">
          <div className="mb-2 flex items-center justify-between gap-2">
            <p className="text-[var(--color-text-muted)]">{t("voiceSettings.candidateHint")}</p>
            <Button
              size="sm"
              variant="secondary"
              className="h-7 shrink-0 px-2.5 text-xs"
              onClick={() => copyCandidate(candidate.content)}
            >
              {t("common:copy")}
            </Button>
          </div>
          <div className="max-h-80 overflow-y-auto scrollbar-subtle">
            <LazyMarkdownRenderer content={candidate.content} isDark={isDark} />
          </div>
        </div>
      )}
    </div>
  );
  const subject = secretaryTaskSubject(task, documentTitle);
  const titleLabel =
    hideKindPrefix && subject
      ? subject
      : subject
        ? `${t(`voiceSettings.kinds.${task.target.kind}`)} · ${subject}`
        : t(`voiceSettings.kinds.${task.target.kind}`);
  if (embedded) return body;
  return (
    <details open={open} className="group py-2.5">
      <summary className="flex cursor-pointer list-none items-center gap-2 rounded-md text-xs leading-5 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)] [&::-webkit-details-marker]:hidden">
        <ChevronDownIcon
          size={13}
          aria-hidden="true"
          className="shrink-0 -rotate-90 text-[var(--color-text-muted)] transition-transform duration-150 group-open:rotate-0"
        />
        <span className="min-w-0 flex-1 truncate font-medium text-[var(--color-text-primary)]">
          {titleLabel}
        </span>
        <span
          className={classNames(
            "shrink-0 rounded-full px-1.5 py-0.5 text-[11px] font-medium leading-none",
            secretaryTaskPhaseBadgeClass(task),
          )}
        >
          {task.cancellation_reason === "shutdown"
            ? t("voiceSettings.interrupted")
            : t(`voiceSettings.phases.${task.phase}`)}
        </span>
        <time
          dateTime={task.created_at}
          className="shrink-0 tabular-nums text-[11px] text-[var(--color-text-muted)]"
        >
          {secretaryTaskTime(task, i18n?.language)}
        </time>
      </summary>
      {body}
    </details>
  );
}
