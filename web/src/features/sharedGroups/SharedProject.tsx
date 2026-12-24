import { useEffect, useState, type ComponentProps } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { SharedFolder } from "./SharedFolder";
import { SharedWorkspace } from "./SharedWorkspace";
import {
  sharedAction,
  spaced,
  workspaceProblem,
  type FolderState,
  type SharedMember,
} from "./sharedGroupApi";

/** 成员各自持有完整文件夹的群组用新面板。旧版文件夹沿用原来的，由群主决定何时升级。 */
export function SharedProject({
  members,
  self,
  ...props
}: ComponentProps<typeof SharedWorkspace> & { members: SharedMember[]; self?: string | null }) {
  const { groupId, onActiveChange } = props;
  const [found, setFound] = useState<{ groupId: string; state?: FolderState; first: boolean }>();
  const current = found?.groupId === groupId ? found : undefined;
  const started = !!current?.state?.started;

  useEffect(() => {
    if (started) {
      onActiveChange(true);
      return;
    }
    let stopped = false;
    let first = true;
    let timer: number | undefined;
    async function refresh() {
      const result = await sharedAction<FolderState>("folder_status", { group_id: groupId });
      if (stopped) return;
      setFound({ groupId, first, state: result.ok ? result.result : undefined });
      first = false;
      timer = window.setTimeout(refresh, 5000);
    }
    void refresh();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [groupId, started, onActiveChange]);

  if (!current) return null;
  if (!started || !current.state)
    return (
      <>
        {props.owner && current.state?.started === false && (
          <Upgrade
            groupId={groupId}
            disabled={props.disabled}
            waiting={(current.state.to_update ?? []).map(
              (handle) => members.find((member) => member.handle === handle)?.name || handle,
            )}
            onBusyChange={props.onBusyChange}
            onDone={(state) => setFound({ groupId, state, first: false })}
          />
        )}
        <SharedWorkspace {...props} />
      </>
    );
  return (
    <SharedFolder
      key={groupId}
      groupId={groupId}
      initial={current.state}
      members={members}
      self={self}
      disabled={props.disabled}
      divided={props.divided}
      entering={!current.first}
    />
  );
}

function Upgrade({
  groupId,
  waiting,
  disabled,
  onBusyChange,
  onDone,
}: {
  groupId: string;
  waiting: string[];
  disabled: boolean;
  onBusyChange: (busy: boolean) => void;
  onDone: (state: FolderState) => void;
}) {
  const { t, i18n } = useTranslation("layout");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const names = waiting.join(i18n.language.startsWith("en") ? ", " : "、");

  async function upgrade() {
    setBusy(true);
    setError("");
    onBusyChange(true);
    try {
      const result = await sharedAction<FolderState>("folder_upgrade", { group_id: groupId });
      if (result.ok) return onDone(result.result);
      const problem = workspaceProblem(result.error.message);
      setError(problem ? t(problem) : result.error.message);
    } finally {
      setBusy(false);
      onBusyChange(false);
    }
  }

  return (
    <section
      aria-labelledby="folder-upgrade"
      className="space-y-3 rounded-xl bg-[var(--glass-tab-bg)]/60 p-3.5 text-sm motion-safe:animate-fade-in"
    >
      <div className="space-y-1">
        <h4 id="folder-upgrade" className="font-medium">
          {t("folder.upgrade.title")}
        </h4>
        <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
          {t("folder.upgrade.effect")}
        </p>
        {waiting.length > 0 && (
          <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
            {spaced(t("folder.upgrade.waiting", { names }))}
          </p>
        )}
      </div>
      {error && (
        <p role="alert" className="break-words text-xs text-[var(--destructive)]">
          {error}
        </p>
      )}
      <div className="flex justify-end">
        <Button type="button" size="sm" disabled={disabled || busy} onClick={() => void upgrade()}>
          {t(busy ? "folder.upgrade.busy" : "folder.upgrade.action")}
        </Button>
      </div>
    </section>
  );
}
