import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, FolderSync, LoaderCircle } from "lucide-react";
import { Button } from "../../components/ui/button";
import { useGroupStore } from "../../stores/useGroupStore";
import { FolderConflictRow } from "./FolderConflictRow";
import { FolderHistorySection } from "./FolderHistorySection";
import { Reveal } from "./Reveal";
import { useLingering } from "./useLingering";
import { WorkspacePath } from "./WorkspaceControls";
import {
  sharedAction,
  spaced,
  workspaceProblem,
  type FolderState,
  type HeldDeletions,
  type LocalFolder,
  type SharedMember,
} from "./sharedGroupApi";

/** 每位成员都有完整一份的共享文件夹：平时只报平安，需要人决定时才出现选项。 */
export function SharedFolder({
  groupId,
  initial,
  members,
  self,
  disabled,
  divided = true,
  entering = false,
}: {
  groupId: string;
  initial: FolderState;
  members: SharedMember[];
  self?: string | null;
  disabled: boolean;
  divided?: boolean;
  /** 刚从旧版升级过来。 */
  entering?: boolean;
}) {
  const { t } = useTranslation("layout");
  const [state, setState] = useState(initial);
  const [pending, setPending] = useState("");
  const [error, setError] = useState("");
  const [offline, setOffline] = useState(false);
  const actors = useGroupStore((s) => (s.selectedGroupId === groupId ? s.actors : null));
  const request = useRef(0);

  useEffect(() => {
    if (pending) return;
    const version = request;
    const timer = window.setInterval(async () => {
      const current = ++version.current;
      const result = await sharedAction<FolderState>("folder_status", { group_id: groupId });
      if (current !== version.current) return;
      setOffline(!result.ok);
      if (result.ok) setState(result.result);
    }, 3000);
    return () => {
      version.current++;
      window.clearInterval(timer);
    };
  }, [groupId, pending]);

  /** 成功时返回空，否则返回给人看的原因。 */
  async function act(id: string, action: string, args: Record<string, unknown>) {
    request.current++;
    setPending(id);
    setError("");
    try {
      const result = await sharedAction<FolderState>(action, { group_id: groupId, ...args });
      if (result.ok) {
        setState(result.result);
        return "";
      }
      const { message } = result.error;
      if (/changed in the meantime/.test(message)) return t("folder.changed");
      const problem = workspaceProblem(message);
      return problem ? t(problem) : message;
    } finally {
      setPending("");
    }
  }

  const person = (handle: string) =>
    handle === self
      ? t("folder.you")
      : members.find((member) => member.handle === handle)?.name || handle;
  const actorName = (agent: string) => actors?.find((actor) => actor.id === agent)?.title || agent;
  const place = (folder: LocalFolder) =>
    folder.agent === "user" ? t("folder.yours") : actorName(folder.agent);

  async function refreshStatus() {
    const current = ++request.current;
    const result = await sharedAction<FolderState>("folder_status", { group_id: groupId });
    if (current !== request.current) return;
    setOffline(!result.ok);
    if (result.ok) setState(result.result);
  }

  const busy = disabled || !!pending;
  const held = useLingering(
    state.folders.filter((folder) => folder.state === "held"),
    (folder) => folder.agent,
  );
  const conflicts = useLingering(state.conflicts ?? [], (conflict) => conflict.id);
  const stuck = state.folders.filter((f) => f.state === "blocked" || f.state === "error");
  const waiting = !!stuck.length || state.folders.some((folder) => folder.state === "held");
  const synced =
    !waiting &&
    state.folders.length > 0 &&
    state.folders.every((f) => f.up_to_date && f.state === "current") &&
    !offline;
  const count = state.conflict_count ?? 0;
  const choose = conflicts.length > 0 && conflicts.every(({ item }) => item.choose);

  return (
    <section
      aria-labelledby="shared-folder"
      className={`min-w-0 space-y-3 text-sm ${entering ? "motion-safe:animate-fade-in" : ""} ${divided ? "border-t border-[var(--glass-border-subtle)] pt-6" : ""}`}
    >
      <div className="flex items-center gap-2">
        <h3 id="shared-folder" className="mr-auto flex items-center gap-2 font-semibold">
          <FolderSync aria-hidden="true" size={16} />
          {t("workspace.title")}
        </h3>
        {!waiting && (
          <span
            role="status"
            className="flex items-center gap-1.5 text-xs text-[var(--color-text-secondary)]"
          >
            {synced ? (
              <Check aria-hidden="true" size={14} />
            ) : (
              <LoaderCircle aria-hidden="true" size={14} className="motion-safe:animate-spin" />
            )}
            {t(synced ? "folder.synced" : offline ? "folder.offline" : "folder.syncing")}
          </span>
        )}
      </div>
      {held.length > 0 && (
        <ul>
          {held.map(({ item: folder, here }) => (
            <li key={folder.agent}>
              <Reveal open={here} appear>
                <Held
                  name={place(folder)}
                  detail={(folder.detail ?? {}) as HeldDeletions}
                  busy={busy}
                  onDecide={async (action, missing) => {
                    const args = { agent: folder.agent, missing };
                    setError(await act(folder.agent, `folder_${action}_deletions`, args));
                  }}
                />
              </Reveal>
            </li>
          ))}
        </ul>
      )}
      {stuck.map((folder) => {
        const detail = typeof folder.detail === "string" ? folder.detail : "";
        const problem = workspaceProblem(detail);
        return (
          <p key={folder.agent} role="status" className="break-words text-xs">
            {folder.state === "blocked"
              ? t("folder.blocked", { name: place(folder), path: detail })
              : problem
                ? t(problem)
                : t("folder.failed", { name: place(folder), reason: detail })}
          </p>
        );
      })}
      {state.paused?.map((handle) => (
        <p key={handle} role="status" className="text-xs">
          {t("folder.paused", { name: person(handle) })}
        </p>
      ))}
      {error && (
        <p role="alert" className="break-words text-xs text-[var(--destructive)]">
          {error}
        </p>
      )}
      <Reveal open={count > 0}>
        <h4 className="pt-2 text-xs font-medium text-[var(--color-text-secondary)]">
          {t(choose ? "folder.conflicts" : "folder.merges", {
            count: count || conflicts.length || 1,
          })}
        </h4>
        <ul className="divide-y divide-[var(--glass-border-subtle)]">
          {conflicts.map(({ item, here }) => (
            <li key={item.id}>
              <Reveal open={here} appear>
                <FolderConflictRow
                  groupId={groupId}
                  conflict={item}
                  merging={
                    item.merging &&
                    (actors?.find((actor) => actor.id === item.merging)?.title || item.merging)
                  }
                  person={person}
                  busy={busy}
                  pending={pending === item.id}
                  onChoose={(keep, now) =>
                    act(item.id, "folder_resolve", { id: item.id, keep, now })
                  }
                />
              </Reveal>
            </li>
          ))}
        </ul>
        {count > (state.conflicts?.length ?? 0) && (
          <p className="text-xs text-[var(--color-text-secondary)]">
            {t("workspace.omitted", { count: count - (state.conflicts?.length ?? 0) })}
          </p>
        )}
      </Reveal>
      <div className="space-y-1.5">
        {state.folders.map((folder) => (
          <WorkspacePath key={folder.agent} path={folder.path} label={place(folder)} />
        ))}
      </div>
      <FolderHistorySection
        groupId={groupId}
        person={person}
        actorName={actorName}
        disabled={busy}
        onRestored={refreshStatus}
      />
    </section>
  );
}

function Held({
  name,
  detail,
  busy,
  onDecide,
}: {
  name: string;
  detail: HeldDeletions;
  busy: boolean;
  onDecide: (action: "confirm" | "restore", missing?: string) => void;
}) {
  const { t } = useTranslation("layout");
  const examples = detail.examples?.slice(0, 3) ?? [];
  const more = (detail.deleted ?? 0) - examples.length;
  return (
    <div
      role="group"
      aria-label={t("folder.held.title")}
      className="space-y-3 rounded-xl bg-[color-mix(in_srgb,var(--destructive)_7%,transparent)] p-3.5"
    >
      <div className="space-y-1">
        <p className="font-medium">
          {spaced(
            detail.missing
              ? t("folder.held.missing", { name })
              : t("folder.held.deleted", { name, count: detail.deleted ?? 0 }),
          )}
        </p>
        <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
          {t("folder.held.safe")}
        </p>
      </div>
      {examples.length > 0 && (
        <ul className="space-y-0.5 break-all font-mono text-xs text-[var(--color-text-secondary)]">
          {examples.map((path) => (
            <li key={path}>{path}</li>
          ))}
          {more > 0 && <li className="font-sans">{t("folder.held.more", { count: more })}</li>}
        </ul>
      )}
      <div className="flex flex-wrap justify-end gap-2">
        {!detail.missing && (
          <Button
            type="button"
            size="sm"
            variant="destructive"
            disabled={busy}
            onClick={() => onDecide("confirm", detail.id ?? "")}
          >
            {t("folder.held.confirm")}
          </Button>
        )}
        <Button
          type="button"
          size="sm"
          variant="default"
          disabled={busy}
          onClick={() => onDecide("restore")}
        >
          {t("folder.held.restore")}
        </Button>
      </div>
    </div>
  );
}
