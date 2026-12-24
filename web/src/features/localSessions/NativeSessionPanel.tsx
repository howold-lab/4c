import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Actor, LocalSessionRecovery } from "../../types";
import {
  fetchLocalSessionRecovery,
  refreshLocalSessionRecovery,
} from "../../services/api/localSessions";
import { Button } from "../../components/ui/button";
import { useGroupStore } from "../../stores/useGroupStore";
import { copyTextToClipboard } from "../../utils/copy";
import { ChevronDownIcon, RefreshIcon } from "../../components/Icons";

type RecoveryState = LocalSessionRecovery["recovery"]["state"];

const codexRecoveryHints: Partial<Record<RecoveryState, string>> = {
  disconnected: "disconnectedCodex",
  host_exited: "hostExitedCodex",
  session_ended: "sessionEndedCodex",
};

const stateDotClass: Record<RecoveryState, string> = {
  connected: "bg-emerald-500",
  disconnected: "bg-amber-500",
  unknown: "bg-amber-500",
  host_exited: "bg-rose-500",
  session_ended: "bg-[var(--color-text-tertiary)]",
  integration_disabled: "bg-rose-500",
  device_access_ended: "bg-rose-500",
};

const reconnectKeyByRuntime: Record<string, string | undefined> = {
  codex: "nativeSession.recovery.codexReconnect",
  claude: "nativeSession.recovery.claudeReconnect",
  pi: "nativeSession.recovery.piReconnect",
  opencode: "nativeSession.recovery.opencodeReconnect",
};

export function NativeSessionPanel({
  actor,
  groupId,
  statusText,
  isVisible,
  canAccessRecovery,
}: {
  actor: Actor;
  groupId: string;
  statusText: string;
  isVisible: boolean;
  canAccessRecovery: boolean;
}) {
  const { t } = useTranslation("actors");
  const showRecovery = Boolean(
    isVisible && canAccessRecovery && groupId && actor.external_session_id,
  );

  return (
    <div className="flex h-full min-h-0 min-w-0 flex-1 overflow-y-auto p-4 sm:p-6 text-sm text-[var(--color-text-secondary)]">
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-4 pb-4">
        {/* 接入状态摘要卡 */}
        <div className="rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--glass-panel-bg)] p-4 sm:p-5 space-y-2.5">
          <p role="status" className="text-base font-semibold text-[var(--color-text-primary)]">
            {statusText}
          </p>
          <p className="leading-relaxed">
            {t(
              actor.runtime === "codex" && actor.external_session_kind === "local"
                ? "nativeSession.codexHint"
                : "nativeSession.hint",
            )}
          </p>
        </div>

        {showRecovery ? (
          <RecoveryGuidance
            // Private data lives only for this visible, authorized binding.
            key={JSON.stringify([
              groupId,
              actor.id,
              actor.generation,
              actor.external_session_id,
              actor.runtime,
            ])}
            actor={actor}
            groupId={groupId}
          />
        ) : null}
      </div>
    </div>
  );
}

function RecoveryGuidance({ actor, groupId }: { actor: Actor; groupId: string }) {
  const { t } = useTranslation("actors");
  const groupState = useGroupStore((state) =>
    state.groupDoc?.group_id === groupId ? state.groupDoc.state : undefined,
  );
  const groupRunning = useGroupStore((state) =>
    state.groupDoc?.group_id === groupId ? state.groupDoc.running : undefined,
  );
  const [projection, setProjection] = useState<LocalSessionRecovery | null>(null);
  const [readFailed, setReadFailed] = useState(false);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [refreshOutcome, setRefreshOutcome] = useState<
    "connected" | "unavailable" | "failed" | null
  >(null);
  // Belongs to one completed check only: any later read, failure or rebinding clears it.
  const [threadNotLoaded, setThreadNotLoaded] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [copyResult, setCopyResult] = useState<{
    field: "cwd" | "command";
    value: string;
    success: boolean;
  } | null>(null);
  const active = useRef(true);
  const requestSeq = useRef(0);
  const refreshInFlight = useRef(false);
  const expansionChosen = useRef(false);
  // A check that finds the thread unloaded marks a receiving member unable to receive. The read
  // that brings that change keeps the reason; any other read drops it.
  const keepReasonOnStop = useRef(false);
  const lastRunning = useRef(actor.running);

  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
      requestSeq.current += 1;
    };
  }, []);

  const load = useCallback(
    async (refresh = false, stoppedReceiving = false) => {
      // A runtime update caused by qualification must not supersede its result.
      if (refreshInFlight.current) return;
      const request = ++requestSeq.current;
      if (refresh) {
        refreshInFlight.current = true;
        setRefreshing(true);
        setRefreshOutcome(null);
      } else setLoading(true);
      setReadFailed(false);
      setCopyResult(null);
      const keepReason = !refresh && stoppedReceiving && keepReasonOnStop.current;
      keepReasonOnStop.current = false;
      if (!keepReason) setThreadNotLoaded(false);
      let confirmedRefresh = false;
      try {
        const response = await (refresh
          ? refreshLocalSessionRecovery(groupId, actor.id)
          : fetchLocalSessionRecovery(groupId, actor.id));
        if (!active.current || request !== requestSeq.current) return;
        const qualificationUnavailable =
          refresh && response.ok && response.result.refresh_status === "unavailable";
        if (
          !response.ok ||
          response.result.group_id !== groupId ||
          response.result.actor_id !== actor.id ||
          // The same URL can now refer to a removed/rejoined Actor's new source.
          response.result.source_id !== actor.external_session_id
        ) {
          throw new Error("Recovery binding could not be confirmed");
        }
        setProjection(response.result);
        const disconnected = response.result.recovery.state === "disconnected";
        if (refresh) {
          const notLoaded =
            response.result.refresh_status === "checked" &&
            response.result.receive_state === "thread_not_loaded" &&
            disconnected;
          setThreadNotLoaded(notLoaded);
          keepReasonOnStop.current = notLoaded;
        } else if (keepReason) setThreadNotLoaded(disconnected);
        confirmedRefresh = refresh;
        const connected = response.result.recovery.state === "connected";
        if (!expansionChosen.current) setExpanded(!connected || qualificationUnavailable);
        const outcome = connected
          ? "connected"
          : response.result.recovery.state === "disconnected"
            ? "unavailable"
            : null;
        setRefreshOutcome((previous) =>
          qualificationUnavailable ? "failed" : refresh || previous === outcome ? outcome : null,
        );
      } catch {
        if (active.current && request === requestSeq.current) {
          setProjection(null);
          setCopyResult(null);
          setRefreshOutcome(refresh ? "failed" : null);
          setThreadNotLoaded(false);
          keepReasonOnStop.current = false;
          if (!refresh) setReadFailed(true);
        }
      } finally {
        if (refresh) {
          refreshInFlight.current = false;
          if (active.current) setRefreshing(false);
        }
        if (active.current && request === requestSeq.current) setLoading(false);
      }
      // The status above comes from the Actor list, which the check may
      // have changed; read it once rather than guessing the new state.
      if (confirmedRefresh && active.current) {
        void useGroupStore.getState().refreshActors(groupId);
      }
    },
    [groupId, actor.id, actor.external_session_id],
  );

  useEffect(() => {
    const stoppedReceiving = lastRunning.current === true && actor.running === false;
    lastRunning.current = actor.running;
    void load(false, stoppedReceiving);
  }, [load, actor.running, actor.enabled, groupState, groupRunning]);

  const copy = async (field: "cwd" | "command", value: string) => {
    const success = await copyTextToClipboard(value);
    if (active.current) setCopyResult({ field, value, success });
  };
  const recovery = projection?.recovery;
  const device = actor.external_session_kind === "device" || projection?.remote === true;
  const localCodex =
    actor.runtime === "codex" &&
    !device &&
    (actor.external_session_kind === "local" || projection !== null);
  const shell = recovery ? { posix: "Bash/zsh", powershell: "PowerShell" }[recovery.shell] : "";
  const hint = recovery
    ? device && recovery.state === "disconnected"
      ? "deviceDisconnected"
      : localCodex && threadNotLoaded
        ? "threadNotLoadedCodex"
        : (localCodex && codexRecoveryHints[recovery.state]) || recovery.state
    : undefined;
  const busy = loading || refreshing;
  const hasCommand = Boolean(recovery?.command?.trim());
  const reconnectKey = actor.runtime ? reconnectKeyByRuntime[actor.runtime] : undefined;
  const accessPaused =
    actor.enabled === false || groupState === "paused" || groupState === "stopped";

  return (
    <section
      aria-label={t("nativeSession.recovery.title")}
      aria-busy={busy}
      className="min-w-0 space-y-4"
    >
      {/* 原生接收通道诊断卡片 */}
      <div className="rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--glass-panel-bg)] p-4 sm:p-5 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2.5 min-w-0">
            {recovery ? (
              <>
                <span
                  aria-hidden="true"
                  className={`h-2.5 w-2.5 shrink-0 rounded-full ${stateDotClass[recovery.state]}`}
                />
                <p role="status" className="text-sm text-[var(--color-text-secondary)]">
                  {t("nativeSession.recovery.stateLabel")}
                  {": "}
                  <span className="font-semibold text-[var(--color-text-primary)]">
                    {t(`nativeSession.recovery.states.${recovery.state}`)}
                  </span>
                </p>
              </>
            ) : loading ? (
              <p role="status" className="text-sm">
                {t("common:loading")}
              </p>
            ) : null}
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busy}
            onClick={() => void load(localCodex)}
          >
            <RefreshIcon className={`mr-1.5 h-3.5 w-3.5 ${busy ? "animate-spin" : ""}`} />
            {t("nativeSession.recovery.refresh")}
          </Button>
        </div>

        {localCodex ? (
          <p className="text-xs text-[var(--color-text-tertiary)]">
            {t("nativeSession.recovery.refreshHint")}
          </p>
        ) : null}

        {readFailed ? (
          <p
            role="alert"
            className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-600 dark:text-rose-400"
          >
            {t("nativeSession.recovery.loadFailed")}
          </p>
        ) : null}

        {refreshing ? (
          <p role="status" className="text-xs text-[var(--color-text-secondary)]">
            {t("nativeSession.recovery.refreshingConnection")}
          </p>
        ) : null}

        {refreshOutcome ? (
          <p
            role={refreshOutcome === "failed" ? "alert" : "status"}
            className={
              refreshOutcome === "failed"
                ? "rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-600 dark:text-rose-400"
                : refreshOutcome === "connected"
                  ? "rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-700 dark:text-emerald-300"
                  : "rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-700 dark:text-amber-300"
            }
          >
            {t(
              refreshOutcome === "connected"
                ? "nativeSession.recovery.refreshConnected"
                : refreshOutcome === "unavailable"
                  ? localCodex
                    ? "nativeSession.recovery.refreshUnavailableCodex"
                    : "nativeSession.recovery.refreshUnavailable"
                  : "nativeSession.recovery.refreshFailed",
            )}
          </p>
        ) : null}

        {hint && (!refreshOutcome || (localCodex && refreshOutcome !== "connected")) ? (
          <p className="leading-relaxed">{t(`nativeSession.recovery.hints.${hint}`)}</p>
        ) : null}

        {accessPaused ? (
          <div className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-800 dark:text-amber-200">
            {t("nativeSession.recovery.admissionHint")}
          </div>
        ) : null}
      </div>
      {localCodex && recovery?.state === "disconnected" ? (
        <details data-codex-receive-faq>
          <summary className="cursor-pointer font-medium text-[var(--color-text-primary)] focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2">
            {t("nativeSession.recovery.codexFaq.title")}
          </summary>
          <p className="mt-2 whitespace-pre-line text-xs">
            {t("nativeSession.recovery.codexFaq.body")}
          </p>
        </details>
      ) : null}

      {/* 原生会话恢复详情折叠卡 */}
      {!device && recovery ? (
        <details
          open={expanded}
          onToggle={(event) => {
            const open = event.currentTarget.open;
            if (open === expanded) return;
            expansionChosen.current = true;
            setExpanded(open);
          }}
          className="group rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--glass-panel-bg)] overflow-hidden"
        >
          <summary className="flex cursor-pointer list-none items-center justify-between gap-2 px-4 py-3 sm:px-5 font-medium text-[var(--color-text-primary)] hover:bg-[var(--color-bg-secondary)]/60 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 [&::-webkit-details-marker]:hidden">
            <span className="flex items-center gap-2">
              <ChevronDownIcon className="h-4 w-4 text-[var(--color-text-tertiary)] transition-transform duration-150 group-open:rotate-180" />
              {t("nativeSession.recovery.title")}
            </span>
          </summary>

          <div className="border-t border-[var(--glass-border-subtle)] px-4 py-4 sm:px-5 min-w-0 space-y-4">
            {recovery ? (
              <>
                {/* 原工作目录 */}
                <div className="space-y-1.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <h4 className="text-xs font-medium uppercase tracking-wide text-[var(--color-text-tertiary)]">
                      {t("nativeSession.recovery.cwdLabel")}
                    </h4>
                    {recovery.cwd ? (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => void copy("cwd", recovery.cwd!)}
                      >
                        {t("nativeSession.recovery.copyDirectory")}
                      </Button>
                    ) : null}
                  </div>
                  {recovery.cwd ? (
                    <code className="block rounded-lg border border-[var(--glass-border-subtle)] bg-[var(--color-bg-secondary)] px-3 py-2 whitespace-pre-wrap break-all text-xs text-[var(--color-text-primary)]">
                      {recovery.cwd}
                    </code>
                  ) : (
                    <p className="text-xs text-[var(--color-text-tertiary)]">
                      {t("nativeSession.recovery.cwdUnknown")}
                    </p>
                  )}
                  {copyResult?.field === "cwd" && copyResult.value === recovery.cwd ? (
                    <p role={copyResult.success ? "status" : "alert"} className="text-xs">
                      {t(
                        copyResult.success ? "common:copied" : "nativeSession.recovery.copyFailed",
                      )}
                    </p>
                  ) : null}
                </div>

                {/* 手动恢复命令：无命令时展示空态引导，避免空白代码块 */}
                <div className="space-y-2 border-t border-[var(--glass-border-subtle)] pt-3">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <h4 className="text-xs font-medium uppercase tracking-wide text-[var(--color-text-tertiary)]">
                      {t("nativeSession.recovery.commandLabel", { shell })}
                    </h4>
                    {hasCommand ? (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        onClick={() => void copy("command", recovery.command)}
                      >
                        {t("nativeSession.recovery.copyCommand")}
                      </Button>
                    ) : null}
                  </div>
                  {hasCommand ? (
                    <>
                      <p className="text-xs">{t("nativeSession.recovery.runWarning", { shell })}</p>
                      <pre className="min-w-0 whitespace-pre-wrap break-all rounded-lg border border-[var(--glass-border-subtle)] bg-[var(--color-bg-secondary)] p-3 font-mono text-xs leading-relaxed text-[var(--color-text-primary)]">
                        <code>{recovery.command}</code>
                      </pre>
                      {copyResult?.field === "command" && copyResult.value === recovery.command ? (
                        <p role={copyResult.success ? "status" : "alert"} className="text-xs">
                          {t(
                            copyResult.success
                              ? "common:copied"
                              : "nativeSession.recovery.copyFailed",
                          )}
                        </p>
                      ) : null}
                    </>
                  ) : (
                    <p className="rounded-lg border border-dashed border-[var(--glass-border-subtle)] px-3 py-2.5 text-xs text-[var(--color-text-tertiary)]">
                      {t("nativeSession.recovery.commandUnavailable")}
                    </p>
                  )}
                </div>

                {reconnectKey ? <p className="text-xs leading-relaxed">{t(reconnectKey)}</p> : null}

                {/* 来源标识：单行截断保留完整文本，悬停可查全称 */}
                <div className="flex items-center gap-2 border-t border-[var(--glass-border-subtle)] pt-3 text-xs text-[var(--color-text-tertiary)]">
                  <span className="shrink-0">{t("nativeSession.recovery.sourceLabel")}:</span>
                  <code
                    title={actor.external_session_id}
                    className="min-w-0 truncate rounded bg-[var(--color-bg-secondary)] px-1.5 py-0.5 font-mono text-[11px]"
                  >
                    {actor.external_session_id}
                  </code>
                </div>
              </>
            ) : null}
          </div>
        </details>
      ) : null}

      <p className="px-1 text-xs text-[var(--color-text-tertiary)]">
        {t("nativeSession.recovery.freshnessHint")}
      </p>
    </section>
  );
}
