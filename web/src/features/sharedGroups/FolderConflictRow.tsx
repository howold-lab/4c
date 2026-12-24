import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, LoaderCircle } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Reveal } from "./Reveal";
import { WorkspaceDiff } from "./WorkspaceDiff";
import { sharedAction, spaced, type FolderComparison, type FolderConflict } from "./sharedGroupApi";

type Keep = "current" | "other" | "both";

/** 去掉文件头；只有一处改动时，也不需要行号标记。 */
function changes(diff: string) {
  const body = diff.replace(/^--- .*\n\+\+\+ .*\n/, "").trimEnd();
  return body.lastIndexOf("\n@@ ") < 0 ? body.replace(/^@@ .*\n/, "") : body;
}

/** 一处冲突：说明谁改了什么，展开后比较。平时由 Agent 合并，没有 Agent 时才由人选。 */
export function FolderConflictRow({
  groupId,
  conflict,
  merging,
  person,
  busy,
  pending,
  onChoose,
}: {
  groupId: string;
  conflict: FolderConflict;
  merging?: string | null;
  person: (handle: string) => string;
  busy: boolean;
  pending: boolean;
  onChoose: (keep: Keep, now: string | null) => Promise<string>;
}) {
  const { t } = useTranslation("layout");
  const manual = !!conflict.choose;
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [shown, setShown] = useState<FolderComparison>();
  const [error, setError] = useState("");
  const panel = useId();

  // 同一个人的两个 Agent 相撞时，写 Agent 的名字才分得清。
  const same = conflict.author === conflict.other_author;
  const mine = same && conflict.agent !== "user" ? conflict.agent : person(conflict.author);
  const other =
    same && conflict.other_agent !== "user" ? conflict.other_agent : person(conflict.other_author);
  const summary = conflict.same
    ? t("folder.same")
    : !conflict.can_swap
      ? t("folder.sameName", { mine, other })
      : conflict.other_deleted
        ? t("folder.deletedOne", { deleted: other, edited: mine })
        : conflict.now === null
          ? t("folder.deletedOne", { deleted: mine, edited: other })
          : t("folder.bothChanged", { mine, other });

  async function load() {
    setLoading(true);
    const args = { group_id: groupId, id: conflict.id };
    const result = await sharedAction<FolderComparison>("folder_compare", args);
    setLoading(false);
    if (result.ok) setShown(result.result);
    return result.ok;
  }

  async function toggle() {
    setError("");
    if (open) return setOpen(false);
    // 先取到内容再展开，高度只变一次。
    if (await load()) setOpen(true);
    else setError(t("folder.compareFailed"));
  }

  async function choose(keep: Keep) {
    if (!shown) return;
    setError("");
    const problem = await onChoose(keep, shown.now);
    if (!problem) return;
    setError(problem);
    void load();
  }

  const waiting = loading || pending;
  return (
    <div className="py-1">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={panel}
        aria-busy={waiting}
        disabled={loading}
        className="flex min-h-11 w-full items-center gap-3 rounded-lg py-1.5 text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-border-focus)]"
        onClick={() => void toggle()}
      >
        <span className="min-w-0 flex-1">
          <span className="block break-all font-medium">
            {conflict.can_swap ? conflict.path : conflict.other_path}
          </span>
          <span className="block text-xs text-[var(--color-text-secondary)]">
            {spaced(summary)}
            {!manual && !conflict.same && (
              <>
                {" · "}
                {merging ? spaced(t("folder.merging", { name: merging })) : t("folder.toMerge")}
              </>
            )}
          </span>
        </span>
        {waiting ? (
          <LoaderCircle
            aria-hidden="true"
            size={16}
            className="shrink-0 text-[var(--color-text-muted)] motion-safe:animate-spin"
          />
        ) : (
          <ChevronDown
            aria-hidden="true"
            size={16}
            className={`shrink-0 text-[var(--color-text-muted)] transition-transform duration-[220ms] ease-out motion-reduce:transition-none ${open ? "rotate-180" : ""}`}
          />
        )}
      </button>
      <div id={panel}>
        <Reveal open={open}>
          {shown && (
            <div className="space-y-3 pb-3 pt-1">
              {shown.diff === null ? (
                <p className="text-xs text-[var(--color-text-secondary)]">
                  {t("folder.noPreview")}
                </p>
              ) : (
                !shown.same &&
                shown.kind !== "file_dir_conflict" &&
                (shown.diff.includes("\n@@ ") ? (
                  <div className="space-y-1.5">
                    <p className="flex flex-wrap gap-x-4 text-xs text-[var(--color-text-secondary)]">
                      <span>− {t("folder.now")}</span>
                      <span>+ {spaced(t("folder.version", { name: other }))}</span>
                    </p>
                    <WorkspaceDiff diff={changes(shown.diff)} />
                    {shown.truncated && <p className="text-xs">{t("workspace.truncated")}</p>}
                  </div>
                ) : (
                  <p className="text-xs text-[var(--color-text-secondary)]">
                    {t("folder.onlyMode")}
                  </p>
                ))
              )}
              {manual && (
                <div className="flex flex-wrap justify-end gap-2">
                  {shown.can_keep_both && (
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      disabled={busy || loading}
                      onClick={() => void choose("both")}
                    >
                      {t("folder.keepBoth")}
                    </Button>
                  )}
                  {shown.can_swap && (
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      disabled={busy || loading}
                      onClick={() => void choose("other")}
                    >
                      {shown.other_deleted
                        ? t("folder.delete")
                        : spaced(t("folder.useOther", { name: other }))}
                    </Button>
                  )}
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    disabled={busy || loading}
                    onClick={() => void choose("current")}
                  >
                    {t(shown.now === null ? "folder.keepDeleted" : "folder.keepCurrent")}
                  </Button>
                </div>
              )}
            </div>
          )}
        </Reveal>
      </div>
      {error && (
        <p role="alert" className="pb-2 text-xs text-[var(--destructive)]">
          {error}
        </p>
      )}
    </div>
  );
}
