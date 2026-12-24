import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, FolderSync, GitBranch, LoaderCircle } from "lucide-react";
import { Button } from "../../components/ui/button";
import { useGroupStore } from "../../stores/useGroupStore";
import { WorkspaceDiff } from "./WorkspaceDiff";
import { WorkspaceConfirm, WorkspacePath } from "./WorkspaceControls";
import {
  sharedAction,
  workspaceProblem,
  type WorkspaceReview,
  type WorkspaceState,
} from "./sharedGroupApi";

type Action = "review" | "publish";

/** 服务端自动同步共享文件夹，这里展示状态并提供审阅和发布操作。 */
export function SharedWorkspace({
  groupId,
  owner,
  disabled,
  divided = true,
  onActiveChange,
  onBusyChange,
}: {
  groupId: string;
  owner: boolean;
  disabled: boolean;
  divided?: boolean;
  /** true 已就绪；undefined 准备中或暂时出错；false 当前服务不支持共享文件夹。 */
  onActiveChange: (active?: boolean) => void;
  onBusyChange: (busy: boolean) => void;
}) {
  const { t } = useTranslation("layout");
  const [state, setState] = useState<WorkspaceState>();
  const [pending, setPending] = useState<Action>();
  const [error, setError] = useState("");
  const [statusError, setStatusError] = useState("");
  const [published, setPublished] = useState("");
  const [review, setReview] = useState<WorkspaceReview>();
  const [expandedBranch, setExpandedBranch] = useState("");
  const actors = useGroupStore((s) => (s.selectedGroupId === groupId ? s.actors : null));
  const version = useRef(0);
  const [retry, setRetry] = useState(0);

  // 持续读取状态：尚未就绪或暂时出错时，下一轮会自动恢复。
  useEffect(() => {
    if (pending) return;
    let stopped = false;
    let timer: number | undefined;
    const request = ++version.current;
    async function refresh() {
      const result = await sharedAction<WorkspaceState>("workspace_status", { group_id: groupId });
      if (stopped || request !== version.current) return;
      if (!result.ok) {
        // 旧服务没有共享文件夹，不再轮询。
        if (
          result.error.code === "unknown_op" ||
          result.error.message === "Unknown shared Group action"
        )
          return onActiveChange(false);
        onActiveChange(undefined);
        setStatusError(result.error.message);
      } else if (typeof result.result.available !== "boolean") {
        onActiveChange(false);
        return;
      } else {
        const next = result.result;
        setStatusError("");
        setState(next);
        if (!next.active) {
          setReview(undefined);
          setPublished("");
        }
        if (!next.available) return onActiveChange(false);
        onActiveChange(next.active || undefined);
      }
      timer = window.setTimeout(refresh, 5000);
    }
    void refresh();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [groupId, pending, retry, onActiveChange]);

  async function run(action: Action, args: Record<string, string>) {
    version.current++;
    setError("");
    setPublished("");
    if (action === "review") setReview(undefined);
    setPending(action);
    onBusyChange(true);
    try {
      const result = await sharedAction<WorkspaceState>("workspace_" + action, {
        group_id: groupId,
        ...args,
      });
      if (!result.ok) {
        setError(result.error.message);
        if (action === "publish") setReview(undefined);
        return;
      }
      const next = result.result;
      if (typeof next.active === "boolean") {
        setState(next);
        onActiveChange(next.active || undefined);
      }
      if (next.error) {
        setError(next.error);
        if (action === "publish") setReview(undefined);
        return;
      }
      if (action === "review") {
        const snapshot = next.review;
        if (snapshot?.branch === args.branch && snapshot.at && snapshot.expected)
          setReview(snapshot);
        else setError(t("workspace.reviewFailed"));
      } else {
        setReview(undefined);
        if (next.main) setPublished(next.main);
      }
    } finally {
      setPending(undefined);
      onBusyChange(false);
    }
  }

  const canManage = owner && state?.owner;
  const busy = disabled || !!pending;
  const active = !!state?.active;
  const failure = error || statusError || state?.error;
  const problem = failure ? workspaceProblem(failure) : undefined;
  const location = state?.source || state?.path;
  // 本机 Agent 的草稿目录由服务端自动准备，这里只读展示。
  const drafts = (state?.watching ?? []).flatMap((id) => {
    const path = state?.paths?.[id];
    if (!path) return [];
    const actor = actors?.find((a) => a.id === id);
    return [{ id, path, name: actor?.title || id }];
  });
  const branches = [
    ...new Set([
      "main",
      ...Object.keys(state?.branches ?? {}),
      ...Object.keys(state?.updates ?? {}),
    ]),
  ];
  const stale =
    review &&
    ((state?.main && review.expected !== state.main) ||
      (state?.branches && review.at !== state.branches[review.branch]));
  if (!failure && !state?.available) return null;
  const preparing = !active && !failure;

  return (
    <section
      aria-labelledby="shared-workspace"
      className={`min-w-0 space-y-3 text-sm ${divided ? "border-t border-[var(--glass-border-subtle)] pt-6" : ""}`}
    >
      <h3 id="shared-workspace" className="flex items-center gap-2 font-semibold">
        <FolderSync aria-hidden="true" size={16} />
        {t("workspace.title")}
      </h3>
      {(preparing || pending) && (
        <p
          role="status"
          className="flex items-center gap-2 text-xs text-[var(--color-text-secondary)]"
        >
          <LoaderCircle aria-hidden="true" size={14} className="motion-safe:animate-spin" />
          {t(pending ? `workspace.busy.${pending}` : "workspace.preparing")}
        </p>
      )}
      {active && (location || drafts.length > 0) && (
        <div className="space-y-1.5">
          {location && !drafts.some((draft) => draft.path === location) && (
            <WorkspacePath key={location} path={location} />
          )}
          {drafts.map((draft) => (
            <WorkspacePath key={draft.id} path={draft.path} label={draft.name} />
          ))}
        </div>
      )}
      {failure && (
        <div className="flex flex-wrap items-center gap-2">
          <p role="alert" className="min-w-0 flex-1 break-words text-xs text-[var(--destructive)]">
            {problem ? t(problem) : failure}
          </p>
          <Button
            size="sm"
            variant="ghost"
            disabled={busy}
            onClick={() => {
              setError("");
              setRetry((n) => n + 1);
            }}
          >
            {t("workspace.retry")}
          </Button>
        </div>
      )}
      {active && !failure && published && published === state?.main && (
        <p role="status" className="text-xs text-[var(--color-text-secondary)]">
          {t("workspace.published")}
        </p>
      )}
      {active && (
        <>
          <ul className="divide-y divide-[var(--glass-border-subtle)]">
            {branches.map((branch) => {
              const update = state.updates?.[branch];
              const expanded = expandedBranch === branch;
              const revision =
                branch === "main" ? state.main : (state.branches?.[branch] ?? update?.revision);
              return (
                <li key={branch} className="flex min-h-11 flex-wrap items-center gap-2 py-1.5">
                  <div className="mr-auto flex min-w-0 items-center gap-2">
                    <GitBranch
                      aria-hidden="true"
                      size={14}
                      className="shrink-0 text-[var(--color-text-muted)]"
                    />
                    <span className="break-all font-medium">{branch}</span>
                    {revision && (
                      <code
                        title={revision}
                        className="rounded bg-[var(--glass-tab-bg)] px-1.5 py-0.5 font-mono text-xs text-[var(--color-text-secondary)]"
                      >
                        {revision.slice(0, 8)}
                      </code>
                    )}
                  </div>
                  {branch === "main" && state.update_available && (
                    <span
                      role="status"
                      className="rounded-md bg-[var(--glass-tab-bg)] px-2 py-0.5 text-xs font-medium text-[var(--color-text-secondary)]"
                    >
                      {t("workspace.newVersion")}
                    </span>
                  )}
                  {update && update.file_count > 0 && (
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      className="gap-1 px-2"
                      aria-expanded={expanded}
                      onClick={() => setExpandedBranch(expanded ? "" : branch)}
                    >
                      {t("workspace.files", { count: update.file_count })}
                      <ChevronDown
                        size={12}
                        aria-hidden="true"
                        className={expanded ? "rotate-180" : ""}
                      />
                    </Button>
                  )}
                  {canManage && branch !== "main" && (
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={busy}
                      onClick={() => void run("review", { branch })}
                    >
                      {t("workspace.review")}
                    </Button>
                  )}
                  {expanded && update && (
                    <div className="min-w-0 basis-full pb-1 pl-6 text-xs text-[var(--color-text-secondary)]">
                      <ul className="max-h-40 space-y-0.5 overflow-auto overscroll-contain break-all font-mono">
                        {update.files.map((file) => (
                          <li key={file}>{file}</li>
                        ))}
                      </ul>
                      {update.file_count > update.files.length && (
                        <p className="mt-1">
                          {t("workspace.omitted", {
                            count: update.file_count - update.files.length,
                          })}
                        </p>
                      )}
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
          {canManage && review && (
            <div className="space-y-3 rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)]/30 p-3.5 motion-safe:animate-fade-in">
              <h4 className="break-all text-xs font-semibold uppercase tracking-wide text-[var(--color-text-secondary)]">
                {review.branch} → main
              </h4>
              <ul className="max-h-32 space-y-0.5 overflow-auto break-all font-mono text-xs text-[var(--color-text-secondary)]">
                {review.files.map((file) => (
                  <li key={file}>{file}</li>
                ))}
              </ul>
              {review.diff && <WorkspaceDiff diff={review.diff} />}
              {review.truncated && <p className="text-xs">{t("workspace.truncated")}</p>}
              {!review.files.length && <p className="text-xs">{t("workspace.empty")}</p>}
              {stale && (
                <p role="alert" className="text-xs">
                  {t("workspace.stale")}
                </p>
              )}
              <WorkspaceConfirm
                key={review.branch + review.at + review.expected}
                disabled={busy || !!failure || !!stale || !review.files.length}
                onClose={() => setReview(undefined)}
                onConfirm={() => {
                  const { branch, at, expected } = review;
                  void run("publish", { branch, at, expected });
                }}
              />
            </div>
          )}
        </>
      )}
    </section>
  );
}
