import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import { Textarea } from "../../components/ui/textarea";
import {
  hasSharedFolder,
  isInvitation,
  sharedAction,
  workspaceProblem,
  type WorkspaceState,
} from "./sharedGroupApi";

/** Admission and the first checkout run together on the host, even if this tab closes. */
export function JoinSharedGroupForm({
  active = true,
  onJoined,
}: {
  active?: boolean;
  onJoined?: (groupId: string) => void;
}) {
  const { t } = useTranslation("modals");
  const { t: layout } = useTranslation("layout");
  const [key, setKey] = useState("");
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [retryGroup, setRetryGroup] = useState("");
  const mounted = useRef(false);
  const activeRef = useRef(active);
  activeRef.current = active;
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const valid = hasSharedFolder(key);
  const problem = workspaceProblem(error);
  const failure = error && (
    <p role="alert" className="break-words text-sm text-[var(--destructive)]">
      {problem ? layout(problem) : error}
    </p>
  );

  // After admission the key may already be spent. Retry only the download.
  if (retryGroup) {
    return (
      <div className="space-y-3">
        <p className="text-sm" role="status">
          {t(busy ? "joinShared.downloading" : "joinShared.downloadFailed")}
        </p>
        {failure}
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              setError("");
              const result = await sharedAction<WorkspaceState>("workspace_fetch", {
                group_id: retryGroup,
                branch: "main",
              });
              if (!mounted.current) return;
              setBusy(false);
              if (!result.ok) setError(result.error.message);
              else if (!result.result.path)
                setError(result.result.error || t("joinShared.noDownload"));
              else if (activeRef.current) onJoined?.(retryGroup);
            }}
          >
            {t("common:retry")}
          </Button>
          <Button variant="ghost" disabled={busy} onClick={() => onJoined?.(retryGroup)}>
            {t("joinShared.enterGroup")}
          </Button>
        </div>
      </div>
    );
  }

  const submitJoin = async () => {
    if (!valid || busy || isInvitation(name)) return;
    setBusy(true);
    setError("");
    const result = await sharedAction<{
      group_id: string;
      workspace?: { path?: string; error?: string };
    }>("join", { key: key.trim(), name });
    if (!mounted.current) return;
    setBusy(false);
    if (!result.ok) return setError(result.error.message);
    setKey("");
    const { group_id, workspace } = result.result;
    if (!workspace?.path || workspace.error) {
      setRetryGroup(group_id);
      setError(workspace?.error || t("joinShared.noDownload"));
    } else if (activeRef.current) {
      onJoined?.(group_id);
    }
  };

  return (
    <form
      className="space-y-3"
      onSubmit={(event) => {
        event.preventDefault();
        void submitJoin();
      }}
    >
      <p className="text-sm text-[var(--color-text-secondary)]">{t("joinShared.intro")}</p>
      <label className="block text-xs font-medium text-[var(--color-text-secondary)]">
        {t("joinShared.key")}
        <Textarea
          className="mt-1 font-mono text-xs"
          rows={3}
          value={key}
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => {
            setKey(event.target.value);
            setError("");
          }}
          placeholder={t("joinShared.keyPlaceholder")}
          disabled={busy}
        />
      </label>
      {key.trim() && !valid && (
        <p role="status" className="text-sm text-[var(--color-text-secondary)]">
          {t("joinShared.needKey")}
        </p>
      )}
      <label className="block text-xs font-medium text-[var(--color-text-secondary)]">
        {t("joinShared.yourName")}
        <Input
          className="mt-1"
          value={name}
          onChange={(event) => setName(event.target.value)}
          placeholder={t("joinShared.yourNamePlaceholder")}
          disabled={busy}
        />
      </label>
      {isInvitation(name) && (
        <p role="alert" className="text-sm text-[var(--destructive)]">
          {t("joinShared.keyInName")}
        </p>
      )}
      <Button type="submit" disabled={!valid || busy || isInvitation(name)}>
        {t("joinShared.join")}
      </Button>
      {busy && (
        <p role="status" className="text-sm text-[var(--color-text-secondary)]">
          {t("joinShared.downloading")}
        </p>
      )}
      {failure}
    </form>
  );
}
