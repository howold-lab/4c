import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { AlertCircle, AlertTriangle, Lock } from "lucide-react";
import { useTranslation } from "react-i18next";
import { ProcessRecoveryDialog } from "../../../components/modals/ProcessRecoveryDialog";
import {
  TerminalActionBar,
  TerminalHeader,
} from "../../../components/agentTerminal/TerminalChrome";
import { getTerminalTheme } from "../../../components/agentTerminal/terminalTheme";
import { Button } from "../../../components/ui/button";
import { EditIcon, LcdIcon, PlusIcon, StopIcon } from "../../../components/Icons";
import { useUIStore } from "../../../stores/useUIStore";
import { structuredVoiceRuntimeLabel } from "../../../features/voice/voiceRuntimeOptions";
import * as api from "../../../services/api";
import type { ProcessRecoveryOwner } from "../../../services/api/processRecovery";
import type { SecretaryRuntimeState } from "../../../services/api/voiceSecretary";
import type { TerminalInterrupt } from "../../../features/voice/NativeSessionTerminal";
import { secretaryTaskSubject } from "./secretaryTaskPresentation";
import { secretaryReadinessIssue } from "../../../features/voice/secretaryReadiness";
import { classNames } from "../../../utils/classNames";

// The runtime reports only the daemon's records, so the review shows that owner alone.
const DAEMON_RECORDS: ProcessRecoveryOwner[] = ["daemon"];

const NativeSessionTerminal = lazy(() =>
  import("../../../features/voice/NativeSessionTerminal").then((module) => ({
    default: module.NativeSessionTerminal,
  })),
);

/** Observes the daemon-owned global session; reads never start model work. */
export function SecretaryRuntimePanel({
  active,
  isDark,
  onEdit,
  runtimeSavedRevision = 0,
}: {
  active: boolean;
  isDark: boolean;
  onEdit?: () => void;
  runtimeSavedRevision?: number;
}) {
  const { t } = useTranslation("settings");
  const restricted = useUIStore((s) => s.canAccessGlobalSettings) === false;
  const [state, setState] = useState<SecretaryRuntimeState | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [recoveryOpen, setRecoveryOpen] = useState(false);
  const [terminalInterrupt, setTerminalInterrupt] = useState<TerminalInterrupt | null>(null);
  const visit = useRef(0);
  const mutation = useRef<number | null>(null);
  const sequence = useRef(0);
  const pendingRead = useRef<number | null>(null);
  // Opening the panel asks for the session once per visit, so its terminal shows
  // before any task. It sends no prompt; a failure is reported, not retried.
  const startAsked = useRef<number | null>(null);
  const load = useCallback(
    async (id: number) => {
      if (id !== visit.current || pendingRead.current === sequence.current) return;
      const read = ++sequence.current;
      pendingRead.current = read;
      try {
        const response = await api.fetchSecretaryRuntime();
        if (id !== visit.current || read !== sequence.current || mutation.current !== null) return;
        if (response.ok) {
          setState(response.result);
          setError("");
          const idle = response.result;
          if (
            idle.phase === "not_started" &&
            idle.ready &&
            !idle.confirmation_terminal &&
            !idle.diagnostic &&
            startAsked.current !== id
          ) {
            startAsked.current = id;
            void api.startSecretaryRuntime().then(
              (started) => {
                if (id !== visit.current) return;
                if (!started.ok) setError(started.error.message);
                else void load(id);
              },
              () => {
                if (id === visit.current) setError(t("voiceSettings.actionFailed"));
              },
            );
          }
        } else setError(response.error.message);
      } catch {
        if (id === visit.current && read === sequence.current)
          setError(t("voiceSettings.loadFailed"));
      } finally {
        if (pendingRead.current === read) pendingRead.current = null;
      }
    },
    [t],
  );
  useEffect(() => {
    const id = ++visit.current;
    sequence.current++;
    mutation.current = null;
    setBusy(false);
    if (!active || restricted) {
      setState(null);
      return;
    }
    void load(id);
    const timer = window.setInterval(() => {
      if (mutation.current === null) void load(id);
    }, 2000);
    return () => {
      visit.current = id + 1;
      window.clearInterval(timer);
    };
  }, [active, load, restricted]);
  // 编辑运行环境并保存后，允许重新拉起一次新会话，避免保持面板打开时停在 not_started
  const appliedSavedRevision = useRef(runtimeSavedRevision);
  useEffect(() => {
    if (runtimeSavedRevision === appliedSavedRevision.current) return;
    appliedSavedRevision.current = runtimeSavedRevision;
    if (!active || restricted) return;
    startAsked.current = null;
    void load(visit.current);
  }, [active, load, restricted, runtimeSavedRevision]);
  const generation = state?.generation || "";
  const buildWebSocketUrl = useCallback(
    (query: string) => api.getSecretaryTerminalWebSocketUrl(generation, query),
    [generation],
  );
  const act = async (action: "reset" | "cancel") => {
    if (!state || busy || mutation.current !== null) return;
    const id = visit.current;
    mutation.current = id;
    sequence.current++;
    setBusy(true);
    try {
      const response =
        action === "reset"
          ? await api.resetSecretaryRuntime(generation)
          : state.task &&
            (await api.cancelSecretaryTask(state.task.target.group_id, state.task.task_id));
      if (id !== visit.current) return;
      if (response && !response.ok) setError(response.error.message);
      else {
        mutation.current = null;
        await load(id);
      }
    } catch {
      if (id === visit.current) setError(t("voiceSettings.actionFailed"));
    } finally {
      if (mutation.current === id) mutation.current = null;
      if (id === visit.current) setBusy(false);
    }
  };
  if (restricted)
    return (
      <section
        data-secretary-runtime
        className="flex min-h-0 flex-1 items-center justify-center p-4"
      >
        <div className="flex max-w-md flex-col items-center rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--color-bg-secondary)] px-6 py-7 text-center">
          <div className="flex h-10 w-10 items-center justify-center rounded-full bg-[var(--color-bg-tertiary)] text-[var(--color-text-secondary)]">
            <LcdIcon icon={Lock} glyph="lock" size={18} aria-hidden="true" />
          </div>
          <p className="mt-3 text-sm leading-6 text-[var(--color-text-secondary)]">
            {t("voiceSettings.resident.adminOnly")}
          </p>
        </div>
      </section>
    );
  const running = state?.phase === "working" || state?.phase === "starting";
  const confirming = Boolean(state?.confirmation_terminal && generation);
  const connected = state?.phase === "ready" || running;
  const showTerminal = Boolean((state?.native_terminal && generation && connected) || confirming);
  const runtime = state?.runtime;
  const readinessIssue = secretaryReadinessIssue(state);
  const diagnostic = error || readinessIssue?.detail || (!readinessIssue && state?.diagnostic);
  const activeInterrupt =
    showTerminal && terminalInterrupt?.generation === generation ? terminalInterrupt : null;

  const statusTone: "error" | "warning" | "active" | "ready" | "idle" =
    diagnostic || readinessIssue
      ? "error"
      : confirming || state?.process_recovery_pending
        ? "warning"
        : running
          ? "active"
          : state?.phase === "ready"
            ? "ready"
            : "idle";

  const statusDotClass =
    statusTone === "error"
      ? "bg-rose-500"
      : statusTone === "warning"
        ? "bg-amber-500 animate-pulse"
        : statusTone === "active"
          ? "bg-[var(--color-accent-primary)] animate-pulse"
          : statusTone === "ready"
            ? "bg-emerald-500"
            : "bg-[var(--color-text-tertiary)]";

  const statusLabel = readinessIssue
    ? t(readinessIssue.titleKey)
    : state
      ? t(`voiceSettings.resident.phases.${state.phase}`)
      : t("common:loading");

  const headerName = runtime
    ? structuredVoiceRuntimeLabel(runtime, "secretary")
    : t("voiceSettings.resident.title");

  const taskSummary =
    running && state?.task
      ? [
          state.group_title || state.task.target.group_id,
          t(`voiceSettings.kinds.${state.task.target.kind}`),
          secretaryTaskSubject(state.task),
        ]
          .filter(Boolean)
          .join(" · ")
      : running && state?.manual_turn
        ? t("voiceSettings.resident.manualTurn")
        : "";

  const canCancelTask = Boolean(running && state?.task);
  const canResetSession = Boolean(!canCancelTask && generation && !confirming);
  const hasFooterActions = Boolean(canCancelTask || canResetSession || showTerminal || onEdit);
  const terminalTheme = getTerminalTheme();

  return (
    <section
      data-secretary-runtime
      className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden"
    >
      <TerminalHeader
        isDark={isDark}
        name={headerName}
        runtime={runtime}
        status={
          <span
            role="status"
            className="inline-flex min-w-0 items-center gap-1.5 text-[var(--color-text-secondary)]"
          >
            <span
              aria-hidden="true"
              data-status-motion={statusTone === "active" ? "working" : undefined}
              data-status-dot={
                statusTone === "error"
                  ? "failed"
                  : statusTone === "warning"
                    ? "attention"
                    : statusTone === "active" || statusTone === "ready"
                      ? "active"
                      : "inactive"
              }
              className={classNames("h-2 w-2 shrink-0 rounded-full", statusDotClass)}
            />
            <span className="truncate">{statusLabel}</span>
          </span>
        }
        details={
          taskSummary ? (
            <span
              className="hidden min-w-0 truncate border-l border-[var(--glass-border-subtle)] pl-3 text-xs text-[var(--color-text-secondary)] sm:block"
              title={taskSummary}
            >
              {taskSummary}
            </span>
          ) : undefined
        }
        mobileDetails={
          taskSummary ? (
            <span
              className="mt-0.5 block min-w-0 truncate text-xs text-[var(--color-text-secondary)] sm:hidden"
              title={taskSummary}
            >
              {taskSummary}
            </span>
          ) : undefined
        }
      />

      {state?.process_recovery_pending ? (
        <div
          data-secretary-process-recovery
          className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-amber-500/25 bg-amber-500/10 px-4 py-2 sm:px-5 dark:border-amber-400/25 dark:bg-amber-400/10"
        >
          <div className="flex min-w-0 flex-1 items-start gap-2">
            <LcdIcon
              icon={AlertTriangle}
              glyph="warning-diamond"
              size={14}
              aria-hidden="true"
              className="mt-0.5 shrink-0 text-amber-600 dark:text-amber-300"
            />
            <p
              data-status-tone="warning"
              className="min-w-0 flex-1 break-words text-xs leading-5 text-amber-800 dark:text-amber-200"
            >
              {t("voiceSettings.resident.processRecoveryPending")}
            </p>
          </div>
          <Button
            size="sm"
            variant="secondary"
            onClick={() => setRecoveryOpen(true)}
            className="h-7 min-h-7 shrink-0 px-2.5 text-xs"
          >
            {t("voiceSettings.resident.reviewProcessRecovery")}
          </Button>
        </div>
      ) : null}

      {diagnostic && (
        <div className="flex shrink-0 items-start gap-2 border-b border-rose-500/25 bg-rose-500/8 px-4 py-2 sm:px-5 dark:border-rose-400/30 dark:bg-rose-500/12">
          <LcdIcon
            icon={AlertCircle}
            glyph="square-alert"
            size={14}
            aria-hidden="true"
            className="mt-0.5 shrink-0 text-rose-600 dark:text-rose-300"
          />
          <p
            role="alert"
            data-status-tone="error"
            className="min-w-0 flex-1 break-words text-xs leading-5 text-rose-700 dark:text-rose-200"
          >
            {diagnostic}
          </p>
        </div>
      )}

      {confirming ? (
        <div className="flex shrink-0 items-start gap-2 border-b border-amber-500/25 bg-amber-500/10 px-4 py-2 sm:px-5 dark:border-amber-400/25 dark:bg-amber-400/12">
          <LcdIcon
            icon={AlertTriangle}
            glyph="warning-diamond"
            size={14}
            aria-hidden="true"
            className="mt-0.5 shrink-0 text-amber-600 dark:text-amber-300"
          />
          <p
            data-secretary-confirmation
            data-status-tone="warning"
            className="min-w-0 flex-1 break-words text-xs leading-5 text-amber-800 dark:text-amber-200"
          >
            {t("voiceSettings.resident.confirmationHint")}
          </p>
        </div>
      ) : null}

      <div className="relative flex min-h-0 flex-1 flex-col overflow-hidden">
        {showTerminal ? (
          <div className="min-h-0 flex-1" data-secretary-native-terminal>
            <Suspense
              fallback={
                <div
                  className="flex h-full items-center justify-center text-xs"
                  style={{
                    backgroundColor: terminalTheme.background,
                    color: terminalTheme.brightBlack,
                  }}
                >
                  {t("common:loading")}
                </div>
              }
            >
              <NativeSessionTerminal
                generation={generation}
                scopeId="voice-secretary"
                runtime={runtime || ""}
                isVisible={active}
                buildWebSocketUrl={buildWebSocketUrl}
                onInterruptChange={setTerminalInterrupt}
                lifecycleHint={t(
                  confirming
                    ? "voiceSettings.resident.confirmationHint"
                    : "voiceSettings.resident.terminalHint",
                )}
                rejectedHint={t("voiceSettings.terminalRejected")}
                reconnectHint={t("voiceSettings.terminalReconnectHint")}
              />
            </Suspense>
          </div>
        ) : (
          <div
            data-secretary-runtime-output
            className="min-h-0 flex-1 overflow-y-auto px-4 py-3.5 font-mono text-[13px] leading-6 scrollbar-subtle sm:px-5"
            style={{ backgroundColor: terminalTheme.background, color: terminalTheme.foreground }}
          >
            {state?.activity ? (
              <p
                data-secretary-runtime-activity
                className="mb-2 flex items-center gap-2 text-xs leading-5"
                style={{ color: terminalTheme.brightBlack }}
              >
                <span
                  aria-hidden="true"
                  className={classNames(
                    "h-1.5 w-1.5 shrink-0 rounded-full",
                    running ? "animate-pulse bg-emerald-400" : "bg-slate-500",
                  )}
                />
                <span className="min-w-0 break-words">{state.activity}</span>
              </p>
            ) : null}
            {state?.progress ? (
              <pre className="whitespace-pre-wrap break-words font-mono text-[13px] leading-6">
                {state.progress}
              </pre>
            ) : !state?.activity ? (
              <p className="text-xs leading-5" style={{ color: terminalTheme.brightBlack }}>
                {t(
                  readinessIssue?.hintKey ??
                    (state?.phase === "not_started"
                      ? "voiceSettings.resident.notStartedHint"
                      : "voiceSettings.resident.outputHint"),
                )}
              </p>
            ) : null}
          </div>
        )}
      </div>

      {hasFooterActions ? (
        <TerminalActionBar>
          {canCancelTask ? (
            <Button
              type="button"
              variant="outline"
              disabled={busy}
              onClick={() => void act("cancel")}
              data-lcd-key
              className="flex-shrink-0"
            >
              <StopIcon size={16} />
              {t("voiceSettings.cancelTask")}
            </Button>
          ) : canResetSession ? (
            <Button
              type="button"
              variant="outline"
              disabled={busy || running || !connected}
              onClick={() => void act("reset")}
              data-lcd-key
              className="flex-shrink-0"
            >
              <PlusIcon size={16} />
              {t("voiceSettings.resident.newSession")}
            </Button>
          ) : null}
          {showTerminal ? (
            <Button
              type="button"
              variant="ghost"
              disabled={!activeInterrupt || busy}
              onClick={() => activeInterrupt?.sendInterrupt()}
              data-lcd-key
              className="flex-shrink-0"
              title={t("actors:sendInterruptTitle")}
              aria-label={t("actors:sendInterruptLabel")}
            >
              ⌃C
            </Button>
          ) : null}
          {onEdit ? (
            <Button
              type="button"
              variant="ghost"
              disabled={busy}
              onClick={onEdit}
              data-lcd-key
              className="flex-shrink-0"
            >
              <EditIcon size={16} />
              {t("common:edit")}
            </Button>
          ) : null}
        </TerminalActionBar>
      ) : null}

      <ProcessRecoveryDialog
        isOpen={recoveryOpen}
        owners={DAEMON_RECORDS}
        isDark={isDark}
        onClose={() => setRecoveryOpen(false)}
      />
    </section>
  );
}
