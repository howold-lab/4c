import type { ComponentProps, ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { EditIcon, TerminalIcon } from "../../components/Icons";
import { SettingsNotice } from "../../components/modals/settings/SettingsKit";
import { Button } from "../../components/ui/button";
import { structuredVoiceRuntimeLabel } from "../voice/voiceRuntimeOptions";
import { ChetLifecycleKey, ChetLifecycleNote, ChetStopWorkButton } from "../chet/ChetLifecycleKey";
import { ChetConfirmationTerminal } from "../chet/ChetConfirmationTerminal";
import {
  chetConfirmationGeneration,
  chetLifecycleNoteKey,
  chetPause,
  type ChetLifecycle,
} from "../chet/chetLifecycle";
import { chetWarningNeedsUser } from "../chet/chetWarnings";
import { isAutoRecoveringAnalystDisconnect } from "./codexVoiceAttention";
import type { ChetConversation } from "../chet/useChetConversation";
import type { CodexVoiceAnalystInfo, CodexVoiceCallInfo } from "../../services/api/codexVoice";
import type { CodexVoiceSessionController } from "./useCodexVoiceSessionController";
import { useAnalystSnapshotPolling } from "./useAnalystSnapshotPolling";
import { VoiceAcpConsole } from "./VoiceAcpConsole";
import { VoiceAnalystTerminal } from "./VoiceAnalystTerminal";

type InterruptChange = ComponentProps<typeof VoiceAnalystTerminal>["onInterruptChange"];

type ChetActivityMetaProps = {
  controller: CodexVoiceSessionController;
  analystPhase: string;
  notReady: boolean;
  attentionCount: number;
  hasNewResult: boolean;
  expanded: boolean;
  lifecycle: ChetLifecycle;
};

function useChetActivityMeta({
  controller,
  analystPhase,
  notReady,
  attentionCount,
  hasNewResult,
  expanded,
  lifecycle,
}: ChetActivityMetaProps) {
  const { t } = useTranslation("modals");
  const runtime = controller.analyst?.runtime;
  const runtimeLabel = runtime ? structuredVoiceRuntimeLabel(runtime, "chet") : "";
  const showSummary = !expanded && !chetPause(lifecycle);
  const phase = controller.analyst?.phase;
  const shortPhase =
    phase === "waiting" || phase === "ready" ? t("codexVoiceReadinessOk") : analystPhase;
  const summary = notReady
    ? t("codexVoiceAnalystNotReady")
    : [runtimeLabel, shortPhase].filter(Boolean).join(" · ");
  const label = t(expanded ? "codexVoiceHideAnalyst" : "codexVoiceShowAnalyst");
  const attention = attentionCount
    ? t("codexVoiceAnalystNeedsInput", { count: attentionCount })
    : hasNewResult
      ? t("codexVoiceAnalystNewResult")
      : "";
  return { showSummary, summary, label, attention };
}

/** 运行态下紧随标题的轻量状态摘要；停机或展开工作过程时收起不占位。 */
export function ChetActivitySummary(props: ChetActivityMetaProps) {
  const { showSummary, summary, attention } = useChetActivityMeta(props);
  if (!showSummary || (!attention && !summary)) return null;
  return (
    <span
      data-codex-voice-analyst-bar=""
      className="min-w-0 truncate text-xs text-[var(--color-text-muted)] @max-[200px]/chetTitle:sr-only"
      title={summary || undefined}
    >
      {attention ? (
        <span data-pending-state className="mr-1.5 font-medium text-[var(--color-accent-primary)]">
          {attention}
        </span>
      ) : null}
      {summary}
    </span>
  );
}

/** 位于顶栏右侧的轻量工作过程开关图标按钮，展开时高亮，有待处理时带圆点提醒。 */
export function ChetActivityToggle({
  onToggle,
  ...metaProps
}: ChetActivityMetaProps & { onToggle(): void }) {
  const { expanded } = metaProps;
  const { showSummary, summary, label, attention } = useChetActivityMeta(metaProps);
  return (
    <Button
      type="button"
      variant="ghost"
      size="icon"
      data-lcd-key
      className={`relative rounded-lg ${
        expanded
          ? "bg-[var(--glass-tab-bg-active)] text-[var(--color-text-primary)] hover:bg-[var(--glass-tab-bg-active)]"
          : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
      }`}
      title={showSummary ? [label, attention, summary].filter(Boolean).join(" · ") : label}
      aria-label={label}
      aria-expanded={expanded}
      aria-controls="codex-voice-analyst-pane"
      onClick={onToggle}
    >
      <TerminalIcon size={17} strokeWidth={1.6} aria-hidden="true" />
      {!expanded && attention ? (
        <span
          data-status-dot="attention"
          className="absolute right-2 top-2 h-1.5 w-1.5 rounded-full bg-amber-500"
          aria-hidden="true"
        />
      ) : null}
    </Button>
  );
}

export function CodexVoiceAnalystPane({
  controller,
  analystPhase,
  visible,
  terminalVisible,
  onInterruptChange,
  isDark,
  notReady = false,
  chet,
  onEdit,
}: {
  controller: CodexVoiceSessionController;
  analystPhase: string;
  visible: boolean;
  terminalVisible: boolean;
  onInterruptChange?: InterruptChange;
  isDark?: boolean;
  notReady?: boolean;
  /** Chet's start and stop; without it the pane offers neither. */
  chet?: Pick<
    ChetConversation,
    "lifecycle" | "settledLifecycle" | "lifecycleAction" | "startChet" | "stopChet" | "status"
  >;
  /** 打开 Chet 运行时/模型编辑弹窗。 */
  onEdit?: () => void;
}) {
  const { t } = useTranslation(["modals", "common"]);
  const analyst = controller.analyst;
  const lifecycle = chet?.lifecycle ?? "running";
  const confirmation = chetConfirmationGeneration(chet?.status);
  const problem = chet?.status?.start_problem;
  // A Chet that is not running fills the pane, as a member's does, with its one Launch key; a
  // stopped Chet's line goes there rather than in the header. The status and the session read
  // the same host state at different times: while they disagree, the session shown keeps the
  // pane until a later read drops it.
  const idle =
    chet && !analyst && (lifecycle === "not_started" || lifecycle === "stopped") ? chet : null;
  const noteKey = idle || confirmation ? "" : chetLifecycleNoteKey(lifecycle);
  const runtime = analyst?.runtime;
  const runtimeLabel = runtime ? structuredVoiceRuntimeLabel(runtime, "chet") : "";
  // Settings changed after this session started: it takes no new input until a restart, but
  // its output stays readable and its current work can still be stopped.
  const inputBlocked = chet?.status?.restart_required ? t("chet.restartRequired.composer") : "";

  return (
    <section
      className={`${visible ? "flex" : "hidden"} min-h-0 min-w-0 flex-col`}
      id="codex-voice-analyst-pane"
      aria-labelledby="codex-voice-analyst-heading"
    >
      <PaneHeader>
        {/* The key moves below the title only when the title itself could not sit beside it. */}
        <div className="min-w-0 flex-[1_1_10rem]">
          <div className="flex min-w-0 items-center gap-2">
            <TerminalIcon size={16} className="flex-none text-[var(--color-accent-primary)]" />
            <h3
              id="codex-voice-analyst-heading"
              className="flex-none whitespace-nowrap text-sm font-semibold text-[var(--color-text-primary)]"
            >
              {t("chet.activity")}
            </h3>
            {runtimeLabel ? (
              <span className="truncate text-xs text-[var(--color-text-muted)]">
                · {runtimeLabel}
              </span>
            ) : null}
          </div>
          {noteKey ? (
            <ChetLifecycleNote lifecycle={lifecycle} className="mt-1 block">
              {t(noteKey)}
            </ChetLifecycleNote>
          ) : confirmation ? null : notReady ? (
            <p
              className="mt-1 text-xs text-amber-700 dark:text-amber-300"
              data-status-tone="warning"
            >
              {t("codexVoiceAnalystNotReady")}
            </p>
          ) : analystPhase && !idle ? (
            <p className="mt-1 text-xs text-[var(--color-text-muted)]">{analystPhase}</p>
          ) : null}
        </div>
        <div className="flex min-w-0 flex-wrap items-center justify-end gap-1">
          {confirmation && idle ? (
            <ChetLifecycleKey chet={idle} variant="outline" />
          ) : controller.analystWorking ? (
            <ChetStopWorkButton controller={controller} className="max-sm:min-h-11" />
          ) : null}
        </div>
      </PaneHeader>

      {controller.analystWarning &&
      !isAutoRecoveringAnalystDisconnect(analyst) &&
      !(analyst?.structured && analyst.warning === "analyst_turn_failed" && analyst.last_error) ? (
        <div
          className="flex-none border-b border-[var(--glass-border-subtle)] px-5 py-2.5"
          role="status"
        >
          <SettingsNotice
            tone={chetWarningNeedsUser(analyst?.warning) ? "warning" : "info"}
            className="break-words"
          >
            {controller.analystWarning}
          </SettingsNotice>
        </div>
      ) : null}

      <div className="min-h-0 flex-1">
        {confirmation ? (
          <ChetConfirmationTerminal
            key={confirmation}
            generation={confirmation}
            isVisible={visible}
            workspace={
              problem?.code === "claude_workspace_untrusted" ? problem.workspace : undefined
            }
          />
        ) : idle ? (
          <PaneEmptyState
            icon={<TerminalIcon size={22} />}
            title={t(
              lifecycle === "stopped"
                ? "chet.lifecycle.stoppedTitle"
                : "chet.lifecycle.notStartedTitle",
            )}
            hint={t(
              lifecycle === "stopped"
                ? "chet.lifecycle.stoppedHint"
                : "chet.lifecycle.notStartedHint",
            )}
            // The console's own actions already hold the primary Launch.
            action={<ChetLifecycleKey chet={idle} variant="outline" />}
          />
        ) : analyst?.structured && analyst.tui_ready ? (
          <StructuredAnalystTerminal
            key={analyst.generation}
            analyst={analyst}
            isVisible={terminalVisible}
            onInterruptChange={onInterruptChange}
            runtime={runtime}
            call={controller.owned ? controller.call : null}
            onAnalystSnapshot={controller.updateAnalystSnapshot}
            readOnly={Boolean(inputBlocked)}
          />
        ) : analyst?.structured ? (
          <VoiceAcpConsole
            key={analyst.generation}
            analyst={analyst}
            visible={terminalVisible}
            call={controller.owned ? controller.call : null}
            isDark={isDark}
            onAnalystSnapshot={controller.updateAnalystSnapshot}
            showReadStatus={controller.owned}
            inputBlocked={inputBlocked}
          />
        ) : analyst?.tui_ready ? (
          <VoiceAnalystTerminal
            key={analyst.generation}
            analyst={analyst}
            isVisible={terminalVisible}
            onInterruptChange={onInterruptChange}
            runtime={runtime}
            readOnly={Boolean(inputBlocked)}
          />
        ) : (
          <PaneEmptyState
            icon={<TerminalIcon size={22} />}
            title={t("codexVoiceAnalystEmptyTitle")}
            hint={t("codexVoiceAnalystTerminalPending")}
          />
        )}
      </div>

      {onEdit ? (
        <div
          data-chet-analyst-footer
          className="flex flex-none items-center justify-between gap-2 border-t border-[var(--glass-border-subtle)] px-4 py-2 sm:px-5"
        >
          {runtimeLabel ? (
            <span className="min-w-0 truncate text-xs text-[var(--color-text-muted)]">
              {runtimeLabel}
            </span>
          ) : (
            <span />
          )}
          <Button
            type="button"
            variant="outline"
            size="sm"
            data-lcd-key
            data-chet-edit-key
            title={t("modals:chet.edit.menu")}
            aria-label={t("modals:chet.edit.menu")}
            className="shrink-0 gap-1.5 max-sm:min-h-11"
            onClick={onEdit}
          >
            <EditIcon size={14} aria-hidden="true" />
            <span>{t("common:edit")}</span>
          </Button>
        </div>
      ) : null}
    </section>
  );
}

/**
 * A managed Analyst that also has its native terminal shows that terminal, where
 * the Runtime asks for its own approvals. The call does not carry the queue or
 * permissions, so the snapshot stays current here as in the structured view.
 */
function StructuredAnalystTerminal({
  analyst,
  isVisible,
  runtime,
  call,
  onAnalystSnapshot,
  onInterruptChange,
  readOnly,
}: {
  analyst: CodexVoiceAnalystInfo;
  isVisible: boolean;
  runtime?: string;
  call: CodexVoiceCallInfo | null;
  onAnalystSnapshot: (analyst: CodexVoiceAnalystInfo) => void;
  onInterruptChange?: InterruptChange;
  readOnly: boolean;
}) {
  useAnalystSnapshotPolling({
    generation: analyst.generation,
    active: isVisible || call?.analyst_generation === analyst.generation,
    onSnapshot: onAnalystSnapshot,
  });
  return (
    <VoiceAnalystTerminal
      analyst={analyst}
      isVisible={isVisible}
      onInterruptChange={onInterruptChange}
      runtime={runtime}
      readOnly={readOnly}
    />
  );
}

function PaneHeader({ className = "flex", children }: { className?: string; children: ReactNode }) {
  return (
    <div
      className={`${className} min-h-14 flex-none items-center justify-between gap-3 border-b border-[var(--glass-border-subtle)] flex-wrap px-4 py-2 sm:px-5`}
    >
      {children}
    </div>
  );
}

function PaneEmptyState({
  icon,
  title,
  hint,
  action,
  live = false,
}: {
  icon: ReactNode;
  title: string;
  hint?: string;
  action?: ReactNode;
  live?: boolean;
}) {
  return (
    <div className="flex h-full min-h-56 flex-col items-center justify-center px-8 py-10 text-center">
      <div
        className={`flex h-12 w-12 items-center justify-center rounded-2xl border border-[var(--glass-border-subtle)] bg-[var(--glass-panel-bg)] text-[var(--color-text-secondary)] ${live ? "animate-pulse" : ""}`}
        aria-hidden="true"
      >
        {icon}
      </div>
      <p className="mt-4 text-sm font-medium text-[var(--color-text-primary)]">{title}</p>
      {hint ? (
        <p className="mt-1.5 max-w-sm text-xs leading-5 text-[var(--color-text-muted)]">{hint}</p>
      ) : null}
      {action ? <div className="mt-4">{action}</div> : null}
    </div>
  );
}
