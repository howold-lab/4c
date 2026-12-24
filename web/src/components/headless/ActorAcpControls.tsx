import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  fetchHeadlessControlState,
  sendHeadlessControl,
  type HeadlessControlState,
} from "../../services/api/headlessControl";
import { Button } from "../ui/button";
import { AcpPermissionList } from "./AcpPermissionList";

export function ActorAcpControls({
  groupId,
  actorId,
  visible,
  readOnly,
  permissionsOnly = false,
}: {
  groupId: string;
  actorId: string;
  visible: boolean;
  readOnly?: boolean;
  permissionsOnly?: boolean;
}) {
  const { t } = useTranslation("actors");
  const [state, setState] = useState<HeadlessControlState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    setState(null);
    setError("");
    if (!visible || readOnly) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    const abort = new AbortController();
    const poll = async () => {
      try {
        const response = await fetchHeadlessControlState(groupId, actorId, abort.signal);
        if (alive && response.ok) setState(response.result.state);
      } catch {
        /* Unmount aborts the read; writes report their own failures. */
      }
      if (alive) timer = setTimeout(() => void poll(), 1200);
    };
    void poll();
    return () => {
      alive = false;
      clearTimeout(timer);
      abort.abort();
    };
  }, [groupId, actorId, visible, readOnly]);
  async function control(
    command:
      | { action: "cancel" }
      | { action: "permission"; request_id: string; allow: boolean }
      | { action: "interaction"; request_id: string; response: unknown },
  ) {
    if (!state || busy) return;
    setBusy(true);
    setError("");
    try {
      const response = await sendHeadlessControl(groupId, actorId, state.generation, command);
      if (!response.ok) setError(response.error.message);
    } catch {
      setError(t("acpControls.error"));
    } finally {
      setBusy(false);
    }
  }
  const showCancel = !permissionsOnly && state?.working;
  if (readOnly || !state || (!showCancel && !state.permissions.length && !error)) return null;
  return (
    <div
      className={
        permissionsOnly
          ? "min-h-0 space-y-2 py-1"
          : "min-h-0 space-y-2 overflow-y-auto border-t border-[var(--glass-border-subtle)] p-3"
      }
    >
      <AcpPermissionList
        key={state.generation}
        permissions={state.permissions}
        onInteract={(request_id, response) =>
          void control({ action: "interaction", request_id, response })
        }
        disabled={busy}
        onRespond={(request_id, allow) => void control({ action: "permission", request_id, allow })}
      />
      {showCancel && (
        <Button
          size="sm"
          variant="secondary"
          disabled={busy}
          onClick={() => void control({ action: "cancel" })}
        >
          {t("acpControls.cancelCurrent")}
        </Button>
      )}
      {error && (
        <p role="alert" className="text-xs text-rose-600 dark:text-rose-400">
          {error}
        </p>
      )}
    </div>
  );
}
