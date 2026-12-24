import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, LoaderCircle } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Reveal } from "./Reveal";
import { REVEAL_MS } from "./revealTiming";
import { WorkspaceDiff } from "./WorkspaceDiff";
import {
  compactDiff,
  isChangedInMeantime,
  sharedAction,
  spaced,
  workspaceProblem,
  type FolderChangeDetail as FolderChangeDetailData,
  type FolderChangeKind,
  type FolderHistoryFile,
  type FolderRestoreResult,
} from "./sharedGroupApi";

type RestoreTarget = "before" | "other";
type DiffTab = "diff" | "other";

const CHANGE_MARK: Record<
  FolderHistoryFile["change"],
  { symbol: string; tone: string; labelKey: string }
> = {
  added: {
    symbol: "+",
    tone: "text-emerald-600 dark:text-emerald-400",
    labelKey: "folder.history.fileAdded",
  },
  changed: {
    symbol: "·",
    tone: "text-[var(--color-text-secondary)]",
    labelKey: "folder.history.fileChanged",
  },
  deleted: {
    symbol: "−",
    tone: "text-[var(--destructive)]",
    labelKey: "folder.history.fileDeleted",
  },
  kept: {
    symbol: "=",
    tone: "text-[var(--color-text-secondary)]",
    labelKey: "folder.history.fileKept",
  },
};

/** 历史记录中的单文件行：展开查看差异与合并另一版，按文件是否最新决定一键恢复或原位确认。 */
export function FolderChangeDetail({
  groupId,
  entryId,
  entryKind,
  file,
  formatActor,
  busy,
  onRestored,
  onRefreshHistory,
}: {
  groupId: string;
  entryId: string;
  entryKind: FolderChangeKind;
  file: FolderHistoryFile;
  formatActor: (author: string, agent: string) => string;
  busy: boolean;
  onRestored: (info: { path: string; to: RestoreTarget; files: number }) => void;
  onRefreshHistory: () => Promise<void>;
}) {
  const { t } = useTranslation("layout");
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [restoring, setRestoring] = useState<RestoreTarget | null>(null);
  const [detail, setDetail] = useState<FolderChangeDetailData | null>(null);
  const [tab, setTab] = useState<DiffTab>("diff");
  const [confirmTo, setConfirmTo] = useState<RestoreTarget | null>(null);
  const [error, setError] = useState("");
  const [stale, setStale] = useState(false);

  const panelId = useId();
  const confirmDescId = useId();
  const itemRef = useRef<HTMLLIElement>(null);
  const confirmBoxRef = useRef<HTMLDivElement>(null);
  const cancelBtnRef = useRef<HTMLButtonElement>(null);
  const requestSeq = useRef(0);

  // 展开单文件 diff 后，若操作区掉在弹窗折线以下，温和滚入视野。
  useEffect(() => {
    if (!open) return;
    const timer = window.setTimeout(() => {
      itemRef.current?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
    }, REVEAL_MS);
    return () => window.clearTimeout(timer);
  }, [open]);

  // 原位确认时优先响应 Escape 关闭确认态，避免直接关闭外层弹窗。
  useEffect(() => {
    if (!confirmTo) return;
    cancelBtnRef.current?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.key !== "Escape" ||
        event.isComposing ||
        !confirmBoxRef.current?.contains(document.activeElement)
      ) {
        return;
      }
      event.preventDefault();
      event.stopPropagation();
      setConfirmTo(null);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [confirmTo]);

  async function loadDetail() {
    const seq = ++requestSeq.current;
    setLoading(true);
    setError("");
    setStale(false);
    try {
      const result = await sharedAction<FolderChangeDetailData>("folder_change", {
        group_id: groupId,
        id: entryId,
        path: file.path,
      });
      if (seq !== requestSeq.current) return false;
      if (result.ok) {
        const nextDetail = result.result;
        setDetail(nextDetail);
        // 保持现状且存在另一版时，默认直接切到另一版对比，减少一次点击。
        if (nextDetail.change === "kept" && entryKind === "merge" && nextDetail.other) {
          setTab("other");
        }
        setConfirmTo(null);
        return true;
      }
      const problem = workspaceProblem(result.error.message);
      setError(problem ? t(problem) : result.error.message || t("folder.compareFailed"));
      return false;
    } finally {
      if (seq === requestSeq.current) setLoading(false);
    }
  }

  async function toggle() {
    if (open) {
      setOpen(false);
      setConfirmTo(null);
      setError("");
      setStale(false);
      return;
    }
    setTab("diff");
    // 先取到差异内容再展开，避免高度二次跳变。
    if (await loadDetail()) setOpen(true);
  }

  async function runRestore(to: RestoreTarget) {
    if (!detail) return;
    setRestoring(to);
    setConfirmTo(null);
    setError("");
    setStale(false);
    try {
      const result = await sharedAction<FolderRestoreResult>("folder_restore", {
        group_id: groupId,
        id: entryId,
        path: file.path,
        to,
        now: detail.now,
      });
      if (result.ok) {
        setOpen(false);
        setDetail(null);
        onRestored({ path: file.path, to, files: result.result.files });
        return;
      }
      // 期间文件已变化：只提示用户刷新重新查看，绝不自动重试。
      if (isChangedInMeantime(result.error)) {
        setStale(true);
        setError(t("folder.history.stale"));
        return;
      }
      const problem = workspaceProblem(result.error.message);
      setError(problem ? t(problem) : result.error.message);
    } finally {
      setRestoring(null);
    }
  }

  function handleRestoreClick(to: RestoreTarget) {
    if (!detail) return;
    if (detail.latest) {
      void runRestore(to);
    } else {
      setConfirmTo(to);
    }
  }

  async function handleRefreshStale() {
    setStale(false);
    setError("");
    await Promise.all([loadDetail(), onRefreshHistory()]);
  }

  const mark = CHANGE_MARK[file.change];
  const waiting = loading || restoring !== null;
  const actionDisabled = busy || waiting;
  const hasOther = entryKind === "merge" && !!detail?.other;
  const otherName = detail?.other ? formatActor(detail.other.author, detail.other.agent) : "";
  const showingOther = tab === "other" && hasOther;
  const activeDiff = showingOther ? (detail?.other?.diff ?? null) : (detail?.diff ?? null);
  const activeTruncated = showingOther ? !!detail?.other?.truncated : !!detail?.truncated;
  const formattedDiff = activeDiff !== null ? compactDiff(activeDiff) : null;
  const isKept = (detail?.change ?? file.change) === "kept";

  return (
    <li ref={itemRef} className="min-w-0">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={panelId}
        aria-busy={waiting}
        disabled={loading}
        className="flex min-h-8 w-full items-center gap-2 rounded-md px-1.5 py-1 text-left transition-colors hover:bg-[var(--glass-tab-bg)]/55 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-border-focus)]"
        onClick={() => void toggle()}
      >
        <span
          aria-hidden="true"
          className={`w-3 shrink-0 text-center font-mono text-xs font-semibold ${mark.tone}`}
        >
          {mark.symbol}
        </span>
        {file.change !== "kept" && <span className="sr-only">{t(mark.labelKey)}</span>}
        <span className="min-w-0 flex-1 break-all font-mono text-xs text-[var(--color-text-primary)]">
          {file.path}
        </span>
        {file.change === "kept" && (
          <span className="shrink-0 text-[11px] text-[var(--color-text-secondary)]">
            {t("folder.history.fileKept")}
          </span>
        )}
        {waiting ? (
          <LoaderCircle
            aria-hidden="true"
            size={14}
            className="shrink-0 text-[var(--color-text-muted)] motion-safe:animate-spin"
          />
        ) : (
          <ChevronDown
            aria-hidden="true"
            size={14}
            className={`shrink-0 text-[var(--color-text-muted)] transition-transform duration-[220ms] ease-out motion-reduce:transition-none ${open ? "rotate-180" : ""}`}
          />
        )}
      </button>

      {!open && error && (
        <p role="alert" className="px-1.5 pb-1 text-xs text-[var(--destructive)]">
          {error}
        </p>
      )}

      <div id={panelId}>
        <Reveal open={open}>
          {detail && (
            <div className="space-y-2.5 pb-2.5 pl-5 pr-1 pt-1.5">
              {hasOther && (
                <div
                  role="tablist"
                  aria-label={t("folder.history.diffSwitch")}
                  className="inline-flex max-w-full flex-wrap gap-1 rounded-lg bg-[var(--glass-tab-bg)]/60 p-0.5 text-xs"
                >
                  <button
                    type="button"
                    role="tab"
                    aria-selected={tab === "diff"}
                    className={`rounded-md px-2 py-1 transition-colors ${
                      tab === "diff"
                        ? "bg-[var(--glass-bg)] font-medium text-[var(--color-text-primary)] shadow-xs"
                        : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                    }`}
                    onClick={() => setTab("diff")}
                  >
                    {t("folder.history.mergeDiff")}
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={tab === "other"}
                    className={`rounded-md px-2 py-1 transition-colors ${
                      tab === "other"
                        ? "bg-[var(--glass-bg)] font-medium text-[var(--color-text-primary)] shadow-xs"
                        : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                    }`}
                    onClick={() => setTab("other")}
                  >
                    {spaced(t("folder.history.otherDiff", { name: otherName }))}
                  </button>
                </div>
              )}

              {showingOther && detail.other?.deleted && activeDiff === null ? (
                <p className="text-xs text-[var(--color-text-secondary)]">
                  {spaced(t("folder.history.otherDeleted", { name: otherName }))}
                </p>
              ) : !showingOther && isKept && !formattedDiff ? (
                <p className="text-xs text-[var(--color-text-secondary)]">
                  {t("folder.history.keptNoChange")}
                </p>
              ) : activeDiff === null ? (
                <p className="text-xs text-[var(--color-text-secondary)]">
                  {t("folder.noPreview")}
                </p>
              ) : formattedDiff ? (
                <div className="space-y-1.5">
                  {showingOther && (
                    <p className="flex flex-wrap gap-x-4 text-xs text-[var(--color-text-secondary)]">
                      <span>− {t("folder.history.mergedResult")}</span>
                      <span>+ {spaced(t("folder.version", { name: otherName }))}</span>
                    </p>
                  )}
                  <WorkspaceDiff diff={formattedDiff} />
                  {activeTruncated && (
                    <p className="text-xs text-[var(--color-text-secondary)]">
                      {t("workspace.truncated")}
                    </p>
                  )}
                </div>
              ) : (
                <p className="text-xs text-[var(--color-text-secondary)]">{t("folder.onlyMode")}</p>
              )}

              {!detail.latest && (
                <p
                  role="status"
                  className="text-xs leading-relaxed text-amber-700 dark:text-amber-400"
                >
                  {t("folder.history.notLatest")}
                </p>
              )}

              {error && (
                <div className="flex flex-wrap items-center gap-2 text-xs text-[var(--destructive)]">
                  <p role="alert" className="min-w-0 flex-1 break-words">
                    {error}
                  </p>
                  {stale && (
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      disabled={loading}
                      onClick={() => void handleRefreshStale()}
                    >
                      {t("folder.history.refresh")}
                    </Button>
                  )}
                </div>
              )}

              {confirmTo ? (
                <div
                  ref={confirmBoxRef}
                  className="flex min-w-0 flex-wrap items-center justify-end gap-2 motion-safe:animate-fade-in"
                >
                  <p
                    id={confirmDescId}
                    className="mr-auto min-w-0 flex-1 basis-48 text-xs leading-relaxed text-[var(--color-text-secondary)]"
                  >
                    {t("folder.history.confirmNotLatest")}
                  </p>
                  <div className="flex gap-1.5">
                    <Button
                      ref={cancelBtnRef}
                      type="button"
                      size="sm"
                      variant="ghost"
                      aria-describedby={confirmDescId}
                      disabled={actionDisabled}
                      onClick={() => setConfirmTo(null)}
                    >
                      {t("common:cancel")}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="default"
                      aria-describedby={confirmDescId}
                      disabled={actionDisabled}
                      onClick={() => void runRestore(confirmTo)}
                    >
                      {t(
                        confirmTo === "other"
                          ? "folder.history.confirmUseOther"
                          : "folder.history.confirmRestore",
                      )}
                    </Button>
                  </div>
                </div>
              ) : (
                <div className="flex flex-wrap justify-end gap-2">
                  {hasOther && detail.other && (
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      disabled={actionDisabled}
                      onClick={() => handleRestoreClick("other")}
                    >
                      {detail.other.deleted
                        ? spaced(t("folder.history.useOtherDeleted", { name: otherName }))
                        : spaced(t("folder.history.useOther", { name: otherName }))}
                    </Button>
                  )}
                  {!isKept && (
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      disabled={actionDisabled}
                      onClick={() => handleRestoreClick("before")}
                    >
                      {t("folder.history.restoreBefore")}
                    </Button>
                  )}
                </div>
              )}
            </div>
          )}
        </Reveal>
      </div>
    </li>
  );
}
