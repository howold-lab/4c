import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { AssistantVoiceDocument, SecretaryTaskSummary } from "../../../types";
import { ChevronDownIcon, ChevronLeftIcon } from "../../../components/Icons";
import { classNames } from "../../../utils/classNames";
import { SecretaryRuntimePanel } from "./SecretaryRuntimePanel";
import { SecretaryTaskStage } from "./SecretaryTaskStage";
import { SecretaryTaskRow } from "./SecretaryTaskRow";
import { useSecretaryTasks } from "./useSecretaryTasks";
import {
  secretaryTaskNeedsAttention,
  secretaryTaskRequiresInlineAction,
  secretaryTaskRunning,
  summarizeSecretaryTasks,
} from "./secretaryTaskLineModel";
import { useUIStore } from "../../../stores/useUIStore";

export function SecretaryTasks({
  groupId,
  active,
  isDark,
  workspace = false,
  kinds,
  documentPath,
  initialTaskId,
  hideReadinessError = false,
  onEdit,
  runtimeSavedRevision,
  onShowExecution,
  onOpenTarget,
  canOpenTarget,
  documents,
  onRetryAccepted,
  onAttentionDocumentsChange,
}: {
  documents?: AssistantVoiceDocument[];
  groupId: string;
  groupTitle?: string;
  active: boolean;
  isDark: boolean;
  workspace?: boolean;
  /** Restricts the compact status line to these task kinds; the workspace shows all. */
  kinds?: SecretaryTaskSummary["target"]["kind"][];
  /** 当前正在查看的文档路径：传入后状态栏优先按当前文档归属展示，避免串入其他文档的报错。 */
  documentPath?: string;
  initialTaskId?: string;
  hideReadinessError?: boolean;
  onOpenTarget?: (task: SecretaryTaskSummary) => void;
  canOpenTarget?: (task: SecretaryTaskSummary) => boolean;
  onEdit?: () => void;
  runtimeSavedRevision?: number;
  onShowExecution?: (task: SecretaryTaskSummary) => void;
  onRetryAccepted?: (task: SecretaryTaskSummary) => void;
  /** 回调所有存在待处理任务的文档路径，供文档列表展示轻提示点。 */
  onAttentionDocumentsChange?: (paths: ReadonlySet<string>) => void;
}) {
  const { t } = useTranslation("settings");
  const runtimeAccessible = useUIStore((state) => state.canAccessGlobalSettings) !== false;
  const controller = useSecretaryTasks(groupId, active, onRetryAccepted);
  const { tasks, coverage, error, loadError } = controller;
  const [selectedTask, setSelectedTask] = useState<{ groupId: string; taskId: string } | null>(() =>
    initialTaskId ? { groupId, taskId: initialTaskId } : null,
  );
  const [historyOpen, setHistoryOpen] = useState(false);
  // History follows its displayed creation time; reminders keep the API's unresolved-first order.
  const groupTasks = tasks
    .filter((task) => task.target.group_id === groupId)
    .sort(
      (a, b) =>
        Date.parse(b.created_at) - Date.parse(a.created_at) || b.task_id.localeCompare(a.task_id),
    );
  const documentTitle = (task: SecretaryTaskSummary) =>
    documents?.find(
      (doc) =>
        (task.target.document_id && doc.document_id === task.target.document_id) ||
        (task.target.document_path && doc.document_path === task.target.document_path),
    )?.title;
  const kindTasks = kinds ? tasks.filter((task) => kinds.includes(task.target.kind)) : tasks;
  const normalizedDocPath = String(documentPath || "").trim();
  const scopedToDocument = Boolean(normalizedDocPath && (!kinds || kinds.includes("document")));
  const lineTasks = scopedToDocument
    ? kindTasks.filter(
        (task) =>
          task.target.kind !== "document" || task.target.document_path === normalizedDocPath,
      )
    : kindTasks;
  const attentionDocPaths = useMemo(() => {
    const paths: string[] = [];
    for (const task of tasks) {
      if (
        task.target.kind === "document" &&
        task.target.document_path &&
        secretaryTaskNeedsAttention(task) &&
        !paths.includes(task.target.document_path)
      ) {
        paths.push(task.target.document_path);
      }
    }
    paths.sort();
    return paths;
  }, [tasks]);
  const attentionDocKey = attentionDocPaths.join("\0");
  const attentionCallbackRef = useRef(onAttentionDocumentsChange);
  attentionCallbackRef.current = onAttentionDocumentsChange;
  useEffect(() => {
    attentionCallbackRef.current?.(new Set(attentionDocKey ? attentionDocKey.split("\0") : []));
  }, [attentionDocKey]);
  const selectedId = selectedTask?.groupId === groupId ? selectedTask.taskId : "";
  const stageTask = groupTasks.find((task) => task.task_id === selectedId);
  const readinessErrorDuplicated =
    hideReadinessError || (workspace && !stageTask && runtimeAccessible);
  const visibleError =
    error || loadError || (readinessErrorDuplicated ? "" : coverage.readiness_error);
  useEffect(() => {
    setSelectedTask(initialTaskId ? { groupId, taskId: initialTaskId } : null);
  }, [groupId, initialTaskId]);
  useEffect(() => {
    setHistoryOpen(false);
  }, [normalizedDocPath]);
  const secondaryCoverageNotes = (
    <>
      {coverage.deferred > 0 && (
        <p role="status" className="mt-2 text-xs leading-5 text-[var(--color-text-secondary)]">
          {t(
            coverage.ready
              ? "voiceSettings.sourcesDeferred"
              : coverage.readiness_code === "not_configured"
                ? "voiceSettings.sourcesUnconfigured"
                : "voiceSettings.sourcesUnavailable",
            { count: coverage.deferred },
          )}
        </p>
      )}
      {coverage.held > 0 && (
        <p role="status" className="mt-2 text-xs leading-5 text-[var(--color-text-secondary)]">
          {t("voiceSettings.sourcesHeld", { count: coverage.held })}
        </p>
      )}
      {coverage.invalid > 0 && (
        <p role="status" className="mt-2 text-xs leading-5 text-[var(--color-text-secondary)]">
          {t("voiceSettings.sourcesInvalid", { count: coverage.invalid })}
        </p>
      )}
      {visibleError && (
        <p
          role="alert"
          data-status-tone="error"
          className="mt-2 text-xs text-rose-600 dark:text-rose-300"
        >
          {visibleError}
        </p>
      )}
    </>
  );
  const coverageNotes = (
    <>
      {coverage.unprocessed > 0 && (
        <p className="mt-2 text-xs leading-5 text-[var(--color-text-secondary)]">
          {t("voiceSettings.sourcesUnprocessed", { count: coverage.unprocessed })}{" "}
          <button
            type="button"
            disabled={controller.busy !== ""}
            onClick={() => void controller.settleUnprocessed("resubmit", coverage.unprocessed)}
            className="font-medium text-[var(--color-accent-primary)] underline-offset-2 hover:underline disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)]"
          >
            {t("voiceSettings.resubmitUnprocessed")}
          </button>
          {" · "}
          <button
            type="button"
            disabled={controller.busy !== ""}
            onClick={() => void controller.settleUnprocessed("discard", coverage.unprocessed)}
            className="font-medium text-rose-600 underline-offset-2 hover:underline disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)] dark:text-rose-300"
          >
            {t("voiceSettings.discardUnprocessed")}
          </button>
        </p>
      )}
      {secondaryCoverageNotes}
    </>
  );

  if (!workspace) {
    const otherDocsHaveAttention =
      scopedToDocument && attentionDocPaths.some((path) => path !== normalizedDocPath);
    const currentDocHasAttention = lineTasks.some(secretaryTaskNeedsAttention);
    // 按文档归属展示未写入输入：若当前文档正常而其他文档有异常，由左侧列表红/黄点提示，避免误导当前文档
    const showUnprocessed =
      coverage.unprocessed > 0 &&
      (!scopedToDocument || currentDocHasAttention || !otherDocsHaveAttention);
    const hasSecondaryNotes = Boolean(
      coverage.deferred > 0 || coverage.held > 0 || coverage.invalid > 0 || visibleError,
    );
    if (!lineTasks.length && !showUnprocessed && !hasSecondaryNotes) return null;
    const summary = summarizeSecretaryTasks(lineTasks, {
      unprocessed: showUnprocessed ? coverage.unprocessed : 0,
    });
    const inlineFocusTask = lineTasks.find(secretaryTaskRequiresInlineAction);
    const runningTask = lineTasks.find(secretaryTaskRunning);
    const retryableAttentionTask = !showUnprocessed
      ? lineTasks.find(
          (task) =>
            secretaryTaskNeedsAttention(task) &&
            !secretaryTaskRequiresInlineAction(task) &&
            task.cleanup_confirmed,
        )
      : undefined;
    const hideKindPrefix = Boolean(kinds?.length === 1 && kinds[0] === "document");
    const isRunningOrQueued = summary.kind === "running" || summary.kind === "queued";
    const summaryText = isRunningOrQueued
      ? t(`voiceSettings.taskLine.${summary.kind}`, { count: summary.count }) +
        (showUnprocessed
          ? ` · ${t("voiceSettings.sourcesUnprocessed", { count: coverage.unprocessed })}`
          : "")
      : showUnprocessed
        ? t("voiceSettings.sourcesUnprocessed", { count: coverage.unprocessed })
        : summary.kind === "attention"
          ? t("voiceSettings.taskLine.attention", { count: summary.count })
          : summary.kind === "recent"
            ? t("voiceSettings.taskLine.recent", { count: summary.count })
            : "";
    const toneAttention = showUnprocessed || summary.kind === "attention";
    const hasTaskBody = Boolean((inlineFocusTask && !historyOpen) || historyOpen);
    return (
      <section
        className={classNames(
          "mt-3 min-w-0 shrink-0 overflow-hidden rounded-xl border transition-colors",
          toneAttention
            ? "border-amber-500/25 bg-amber-500/[0.04] dark:border-amber-400/20 dark:bg-amber-400/[0.05]"
            : summary.kind === "running"
              ? "border-[var(--glass-panel-border)] bg-[var(--color-bg-secondary)]/70"
              : "border-[var(--glass-border-subtle)] bg-[var(--color-bg-secondary)]/50",
        )}
        aria-label={t("voiceSettings.tasks")}
        data-secretary-tasks
      >
        {summaryText ? (
          <div className="flex min-h-9 flex-wrap items-center gap-x-2 gap-y-1.5 px-3 py-1.5 text-xs">
            <div className="flex min-w-0 flex-1 items-center gap-2 font-medium text-[var(--color-text-primary)]">
              <span
                aria-hidden="true"
                data-status-motion={summary.kind === "running" ? "working" : undefined}
                data-status-dot={
                  toneAttention ? "attention" : summary.kind === "running" ? "active" : "inactive"
                }
                className={
                  toneAttention
                    ? "h-2 w-2 shrink-0 rounded-full bg-amber-500"
                    : summary.kind === "running"
                      ? "h-2 w-2 shrink-0 animate-pulse rounded-full bg-[var(--color-accent-primary)]"
                      : "h-2 w-2 shrink-0 rounded-full bg-[var(--color-text-tertiary)]"
                }
              />
              <span className="min-w-0 flex-1 truncate">{summaryText}</span>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              {showUnprocessed ? (
                <>
                  <button
                    type="button"
                    disabled={controller.busy !== ""}
                    onClick={() =>
                      void controller.settleUnprocessed("resubmit", coverage.unprocessed)
                    }
                    className="inline-flex h-6 items-center rounded-md border border-[var(--glass-border-subtle)] bg-[var(--color-bg-primary)] px-2 text-xs font-medium text-[var(--color-text-primary)] transition-colors hover:bg-[var(--color-bg-tertiary)] disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)]"
                  >
                    {t("voiceSettings.resubmitUnprocessed")}
                  </button>
                  <button
                    type="button"
                    disabled={controller.busy !== ""}
                    onClick={() =>
                      void controller.settleUnprocessed("discard", coverage.unprocessed)
                    }
                    className="inline-flex h-6 items-center rounded-md px-1.5 text-xs font-medium text-rose-600 transition-colors hover:bg-rose-500/10 disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)] dark:text-rose-300"
                  >
                    {t("voiceSettings.discardUnprocessed")}
                  </button>
                </>
              ) : retryableAttentionTask && !inlineFocusTask ? (
                <button
                  type="button"
                  disabled={controller.busy !== ""}
                  onClick={() => void controller.act(retryableAttentionTask, "retry")}
                  className="inline-flex h-6 items-center rounded-md border border-[var(--glass-border-subtle)] bg-[var(--color-bg-primary)] px-2 text-xs font-medium text-[var(--color-text-primary)] transition-colors hover:bg-[var(--color-bg-tertiary)] disabled:opacity-50 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)]"
                >
                  {t(
                    retryableAttentionTask.phase === "done"
                      ? "voiceSettings.syncResult"
                      : "voiceSettings.retryTask",
                  )}
                </button>
              ) : runningTask && onShowExecution ? (
                <button
                  type="button"
                  onClick={() => onShowExecution(runningTask)}
                  className="inline-flex h-6 items-center rounded-md px-1.5 text-xs font-medium text-[var(--color-text-secondary)] transition-colors hover:bg-black/[0.04] hover:text-[var(--color-text-primary)] focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)] dark:hover:bg-white/[0.06]"
                >
                  {t("voiceSettings.viewExecution")}
                </button>
              ) : null}
              {lineTasks.length > 0 ? (
                <button
                  type="button"
                  data-secretary-tasks-toggle
                  aria-expanded={historyOpen}
                  onClick={() => setHistoryOpen((open) => !open)}
                  className="inline-flex h-6 items-center gap-1 rounded-md px-1.5 text-xs font-medium text-[var(--color-text-secondary)] transition-colors hover:bg-black/[0.04] hover:text-[var(--color-text-primary)] focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)] dark:hover:bg-white/[0.06]"
                >
                  <span>{t("voiceSettings.taskLine.details")}</span>
                  <ChevronDownIcon
                    size={13}
                    aria-hidden="true"
                    className={classNames(
                      "shrink-0 text-[var(--color-text-muted)] transition-transform duration-150",
                      historyOpen && "rotate-180",
                    )}
                  />
                </button>
              ) : null}
            </div>
          </div>
        ) : null}
        {hasSecondaryNotes ? (
          <div
            className={classNames(
              "space-y-1 px-3 pb-2.5 text-xs leading-5 [&>p]:mt-0",
              summaryText ? "pt-0" : "pt-2.5",
            )}
          >
            {secondaryCoverageNotes}
          </div>
        ) : null}
        {inlineFocusTask && !historyOpen ? (
          <div className="border-t border-[var(--glass-border-subtle)]/80 bg-[var(--color-bg-primary)]/70 px-3">
            <SecretaryTaskRow
              key={inlineFocusTask.task_id}
              task={inlineFocusTask}
              documentTitle={documentTitle(inlineFocusTask)}
              hideKindPrefix={hideKindPrefix}
              controller={controller}
              isDark={isDark}
              open
              onShowExecution={onShowExecution}
            />
          </div>
        ) : null}
        <div
          hidden={!historyOpen}
          className={classNames(
            "max-h-64 divide-y divide-[var(--glass-border-subtle)]/80 overflow-y-auto bg-[var(--color-bg-primary)]/70 px-3 scrollbar-subtle",
            hasTaskBody && "border-t border-[var(--glass-border-subtle)]/80",
          )}
        >
          {(historyOpen ? lineTasks : lineTasks.filter((task) => task !== inlineFocusTask)).map(
            (task) => (
              <SecretaryTaskRow
                key={task.task_id}
                task={task}
                documentTitle={documentTitle(task)}
                hideKindPrefix={hideKindPrefix}
                controller={controller}
                isDark={isDark}
                onShowExecution={onShowExecution}
              />
            ),
          )}
        </div>
      </section>
    );
  }

  return (
    <section
      className={classNames(
        "flex min-h-0 min-w-0 flex-1 flex-col",
        stageTask && "gap-3.5 px-4 py-4 sm:px-5 sm:py-5",
      )}
      aria-label={stageTask ? t("voiceSettings.executionTitle") : t("voiceSettings.resident.title")}
      data-secretary-tasks
    >
      {stageTask && (
        <div className="flex shrink-0 items-center">
          <button
            type="button"
            onClick={() => setSelectedTask(null)}
            className="inline-flex min-h-8 shrink-0 items-center gap-1 rounded-lg px-2 text-xs font-medium text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg-tertiary)] hover:text-[var(--color-text-primary)] focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)]"
          >
            <ChevronLeftIcon size={14} aria-hidden="true" />
            {t("voiceSettings.resident.backToSecretary")}
          </button>
        </div>
      )}
      <div
        className={classNames(
          "shrink-0 empty:hidden",
          !stageTask && "max-h-[30%] overflow-y-auto px-4 py-2 sm:px-5",
        )}
      >
        {coverageNotes}
      </div>
      {!stageTask ? (
        <SecretaryRuntimePanel
          active={active}
          isDark={isDark}
          onEdit={onEdit}
          runtimeSavedRevision={runtimeSavedRevision}
        />
      ) : (
        <SecretaryTaskStage
          key={`${groupId}:${stageTask?.task_id || "empty"}`}
          task={stageTask}
          documentTitle={stageTask ? documentTitle(stageTask) : undefined}
          active={active}
          isDark={isDark}
          controller={controller}
          onOpenTarget={
            stageTask && (!canOpenTarget || canOpenTarget(stageTask)) ? onOpenTarget : undefined
          }
        />
      )}
    </section>
  );
}
