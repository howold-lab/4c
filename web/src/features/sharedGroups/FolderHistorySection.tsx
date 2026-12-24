import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, GitMerge, History, LoaderCircle, RefreshCw } from "lucide-react";
import { Button } from "../../components/ui/button";
import { formatFullTime, formatTime } from "../../utils/time";
import { FolderChangeDetail } from "./FolderChangeDetail";
import { Reveal } from "./Reveal";
import { REVEAL_MS } from "./revealTiming";
import {
  isChangedInMeantime,
  sharedAction,
  spaced,
  workspaceProblem,
  type FolderHistoryEntry,
  type FolderHistoryResult,
  type FolderRestoreResult,
} from "./sharedGroupApi";

type HistoryFilter = "all" | "merge";

/** 单条记录包含大量文件（如初始导入）时，默认只展示前几行，避免压过后面的记录。 */
const FILE_PREVIEW_LIMIT = 5;

/** 共享文件夹改动记录：默认折叠不打扰，展开后突出自动合并记录并支持一键恢复。 */
export function FolderHistorySection({
  groupId,
  person,
  actorName,
  disabled,
  onRestored,
}: {
  groupId: string;
  person: (handle: string) => string;
  actorName: (agent: string) => string;
  disabled: boolean;
  onRestored: () => Promise<void>;
}) {
  const { t, i18n } = useTranslation("layout");
  const [open, setOpen] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [entries, setEntries] = useState<FolderHistoryEntry[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [version, setVersion] = useState<string | null | undefined>(undefined);
  const [filter, setFilter] = useState<HistoryFilter>("all");
  const [error, setError] = useState("");
  const [stale, setStale] = useState(false);
  const [notice, setNotice] = useState("");
  const [confirmEntryId, setConfirmEntryId] = useState<string | null>(null);
  const [restoringEntryId, setRestoringEntryId] = useState<string | null>(null);
  const [expandedEntries, setExpandedEntries] = useState<Record<string, boolean>>({});

  const panelId = useId();
  const confirmDescId = useId();
  const sectionRef = useRef<HTMLDivElement>(null);
  const confirmBoxRef = useRef<HTMLDivElement>(null);
  const cancelBtnRef = useRef<HTMLButtonElement>(null);
  const requestSeq = useRef(0);
  const pendingScroll = useRef(false);

  // 展开改动记录后，若新增列表落出弹窗底部，温和地滚入视野。
  useEffect(() => {
    if (!open || !loaded || !pendingScroll.current) return;
    pendingScroll.current = false;
    const timer = window.setTimeout(() => {
      sectionRef.current?.scrollIntoView?.({ behavior: "smooth", block: "nearest" });
    }, REVEAL_MS);
    return () => window.clearTimeout(timer);
  }, [open, loaded]);

  // 原位确认时优先响应 Escape 退出确认态。
  useEffect(() => {
    if (!confirmEntryId) return;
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
      setConfirmEntryId(null);
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [confirmEntryId]);

  const loadHistory = useCallback(
    async (
      mode: "refresh" | "more",
      options?: { before?: string | null; targetFilter?: HistoryFilter },
    ) => {
      const seq = ++requestSeq.current;
      const activeFilter = options?.targetFilter ?? filter;
      if (mode === "refresh") setLoading(true);
      else setLoadingMore(true);
      setError("");
      setStale(false);
      try {
        const args: Record<string, unknown> = { group_id: groupId };
        if (activeFilter === "merge") args.kind = "merge";
        if (mode === "more" && options?.before) args.before = options.before;
        const result = await sharedAction<FolderHistoryResult>("folder_history", args);
        if (seq !== requestSeq.current) return;
        if (!result.ok) {
          const problem = workspaceProblem(result.error.message);
          setError(problem ? t(problem) : result.error.message);
          return;
        }
        const incoming = result.result.changes ?? [];
        if (mode === "refresh") {
          setEntries(incoming);
          setVersion(result.result.version);
          setLoaded(true);
        } else {
          // 翻页追加时不覆盖顶层 version，避免掩盖列表顶部可能新到达的改动。
          setEntries((prev) => {
            const seen = new Set(prev.map((item) => item.id));
            return [...prev, ...incoming.filter((item) => !seen.has(item.id))];
          });
        }
        setNextCursor(result.result.next ?? null);
      } finally {
        if (seq === requestSeq.current) {
          if (mode === "refresh") setLoading(false);
          else setLoadingMore(false);
        }
      }
    },
    [filter, groupId, t],
  );

  function selectFilter(nextFilter: HistoryFilter) {
    if (nextFilter === filter) return;
    setFilter(nextFilter);
    setConfirmEntryId(null);
    setNotice("");
    setNextCursor(null);
    void loadHistory("refresh", { targetFilter: nextFilter });
  }

  function toggleOpen() {
    if (open) {
      setOpen(false);
      setConfirmEntryId(null);
      pendingScroll.current = false;
      return;
    }
    setOpen(true);
    setNotice("");
    pendingScroll.current = true;
    void loadHistory("refresh");
  }

  function formatActor(author: string, agent: string) {
    const who = person(author);
    if (agent === "user") return who;
    return `${who} · ${actorName(agent)}`;
  }

  async function restoreEntry(entry: FolderHistoryEntry) {
    setRestoringEntryId(entry.id);
    setConfirmEntryId(null);
    setError("");
    setStale(false);
    setNotice("");
    try {
      const args: Record<string, unknown> = { group_id: groupId, id: entry.id };
      if (version !== undefined) args.now = version;
      const result = await sharedAction<FolderRestoreResult>("folder_restore", args);
      if (result.ok) {
        const count = result.result.files;
        setNotice(t("folder.history.restoredCount", { count }));
        await Promise.all([loadHistory("refresh"), onRestored()]);
        return;
      }
      if (isChangedInMeantime(result.error)) {
        setStale(true);
        setError(t("folder.history.stale"));
        return;
      }
      const problem = workspaceProblem(result.error.message);
      setError(problem ? t(problem) : result.error.message);
    } finally {
      setRestoringEntryId(null);
    }
  }

  async function handleFileRestored(info: { path: string; to: "before" | "other"; files: number }) {
    setNotice(
      spaced(
        t(
          info.to === "other" ? "folder.history.restoredOtherFile" : "folder.history.restoredFile",
          { path: info.path },
        ),
      ),
    );
    await Promise.all([loadHistory("refresh"), onRestored()]);
  }

  const busy = disabled || restoringEntryId !== null;
  const showFilter = loaded && (entries.length > 0 || filter === "merge");

  return (
    <div ref={sectionRef} className="min-w-0 border-t border-[var(--glass-border-subtle)] pt-2">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={panelId}
        className="flex min-h-9 w-full items-center gap-2 rounded-lg py-1 text-left text-xs font-medium text-[var(--color-text-secondary)] transition-colors hover:text-[var(--color-text-primary)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-border-focus)]"
        onClick={toggleOpen}
      >
        <History aria-hidden="true" size={14} className="shrink-0" />
        <span className="mr-auto">{t("folder.history.title")}</span>
        {open && loading && (
          <LoaderCircle
            aria-hidden="true"
            size={14}
            className="shrink-0 text-[var(--color-text-muted)] motion-safe:animate-spin"
          />
        )}
        <ChevronDown
          aria-hidden="true"
          size={15}
          className={`shrink-0 text-[var(--color-text-muted)] transition-transform duration-[220ms] ease-out motion-reduce:transition-none ${open ? "rotate-180" : ""}`}
        />
      </button>

      <div id={panelId}>
        <Reveal open={open}>
          <div className="space-y-2.5 pb-1 pt-2">
            {(showFilter || loaded) && (
              <div className="flex flex-wrap items-center gap-2">
                {showFilter && (
                  <div
                    role="group"
                    aria-label={t("folder.history.filterLabel")}
                    className="inline-flex gap-1 rounded-lg bg-[var(--glass-tab-bg)]/60 p-0.5 text-xs"
                  >
                    <button
                      type="button"
                      aria-pressed={filter === "all"}
                      className={`rounded-md px-2 py-0.5 transition-colors ${
                        filter === "all"
                          ? "bg-[var(--glass-bg)] font-medium text-[var(--color-text-primary)] shadow-xs"
                          : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                      }`}
                      onClick={() => selectFilter("all")}
                    >
                      {t("folder.history.filterAll")}
                    </button>
                    <button
                      type="button"
                      aria-pressed={filter === "merge"}
                      className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 transition-colors ${
                        filter === "merge"
                          ? "bg-[var(--glass-bg)] font-medium text-[var(--color-text-primary)] shadow-xs"
                          : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                      }`}
                      onClick={() => selectFilter("merge")}
                    >
                      <GitMerge aria-hidden="true" size={12} />
                      {t("folder.history.filterMerges")}
                    </button>
                  </div>
                )}
                <Button
                  type="button"
                  size="iconSm"
                  variant="ghost"
                  className="ml-auto"
                  title={t("folder.history.refresh")}
                  aria-label={t("folder.history.refresh")}
                  disabled={loading || loadingMore}
                  onClick={() => void loadHistory("refresh")}
                >
                  <RefreshCw
                    aria-hidden="true"
                    size={13}
                    className={loading ? "motion-safe:animate-spin" : ""}
                  />
                </Button>
              </div>
            )}

            {notice && (
              <p role="status" className="text-xs text-[var(--color-text-secondary)]">
                {notice}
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
                    onClick={() => void loadHistory("refresh")}
                  >
                    {t("folder.history.refresh")}
                  </Button>
                )}
              </div>
            )}

            {!loaded && loading ? (
              <p className="py-2 text-xs text-[var(--color-text-secondary)]">
                {t("folder.history.loading")}
              </p>
            ) : entries.length === 0 ? (
              !error && (
                <p className="py-2 text-xs text-[var(--color-text-secondary)]">
                  {t(filter === "merge" ? "folder.history.emptyMerges" : "folder.history.empty")}
                </p>
              )
            ) : (
              <ul className="divide-y divide-[var(--glass-border-subtle)]">
                {entries.map((entry) => {
                  const isMerge = entry.kind === "merge";
                  const isAutoMerge = isMerge && entry.agent !== "user";
                  const changedSince = entry.changed_since ?? 0;
                  const hasOnlyKept =
                    entry.files.length > 0 &&
                    entry.file_count === entry.files.length &&
                    entry.files.every((file) => file.change === "kept");
                  const isoTime = Number.isFinite(entry.received_at)
                    ? new Date(entry.received_at).toISOString()
                    : undefined;
                  const relativeTime = formatTime(isoTime, i18n.language);
                  const omitted = Math.max(0, entry.file_count - entry.files.length);
                  const collapsible = entry.files.length > FILE_PREVIEW_LIMIT;
                  const filesExpanded = !collapsible || !!expandedEntries[entry.id];
                  const shownFiles = filesExpanded
                    ? entry.files
                    : entry.files.slice(0, FILE_PREVIEW_LIMIT);
                  const hiddenLoaded = entry.files.length - shownFiles.length;
                  const confirming = confirmEntryId === entry.id;
                  const restoring = restoringEntryId === entry.id;

                  return (
                    <li key={entry.id} className="space-y-1.5 py-2.5 first:pt-1">
                      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs">
                        {isMerge && (
                          <span className="inline-flex items-center gap-1 rounded-md bg-[var(--glass-tab-bg)] px-1.5 py-0.5 font-medium text-[var(--color-text-primary)]">
                            <GitMerge aria-hidden="true" size={12} />
                            {t(isAutoMerge ? "folder.history.autoMerged" : "folder.history.merged")}
                          </span>
                        )}
                        <span className="font-medium text-[var(--color-text-primary)]">
                          {spaced(formatActor(entry.author, entry.agent))}
                        </span>
                        <time
                          dateTime={isoTime}
                          title={formatFullTime(isoTime)}
                          className="text-[var(--color-text-secondary)]"
                        >
                          {t("folder.history.receivedAt", { time: relativeTime })}
                        </time>
                        {!confirming && !hasOnlyKept && (
                          <Button
                            type="button"
                            size="sm"
                            variant="ghost"
                            className="ml-auto h-6 px-2 text-xs text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                            disabled={busy}
                            onClick={() => {
                              setError("");
                              setStale(false);
                              if (changedSince > 0) {
                                setConfirmEntryId(entry.id);
                              } else {
                                void restoreEntry(entry);
                              }
                            }}
                          >
                            {restoring ? (
                              <LoaderCircle
                                aria-hidden="true"
                                size={12}
                                className="motion-safe:animate-spin"
                              />
                            ) : (
                              t(
                                entry.file_count === 1
                                  ? "folder.history.restoreEntryOne"
                                  : "folder.history.restoreEntryAll",
                              )
                            )}
                          </Button>
                        )}
                      </div>

                      {confirming && (
                        <div
                          ref={confirmBoxRef}
                          className="flex min-w-0 flex-wrap items-center justify-end gap-2 rounded-lg bg-[var(--glass-tab-bg)]/60 px-2.5 py-2 motion-safe:animate-fade-in"
                        >
                          <p
                            id={confirmDescId}
                            className="mr-auto min-w-0 flex-1 basis-48 text-xs leading-relaxed text-amber-700 dark:text-amber-400"
                          >
                            {t("folder.history.confirmEntryNotLatest", { count: changedSince })}
                          </p>
                          <div className="flex gap-1.5">
                            <Button
                              ref={cancelBtnRef}
                              type="button"
                              size="sm"
                              variant="ghost"
                              aria-describedby={confirmDescId}
                              disabled={busy}
                              onClick={() => setConfirmEntryId(null)}
                            >
                              {t("common:cancel")}
                            </Button>
                            <Button
                              type="button"
                              size="sm"
                              variant="default"
                              aria-describedby={confirmDescId}
                              disabled={busy}
                              onClick={() => void restoreEntry(entry)}
                            >
                              {t("folder.history.confirmRestore")}
                            </Button>
                          </div>
                        </div>
                      )}

                      <ul className="space-y-0.5">
                        {shownFiles.map((file) => (
                          <FolderChangeDetail
                            key={`${entry.id}:${file.path}`}
                            groupId={groupId}
                            entryId={entry.id}
                            entryKind={entry.kind}
                            file={file}
                            formatActor={formatActor}
                            busy={busy}
                            onRestored={(info) => void handleFileRestored(info)}
                            onRefreshHistory={() => loadHistory("refresh")}
                          />
                        ))}
                      </ul>

                      {collapsible && !filesExpanded && (
                        <button
                          type="button"
                          className="rounded-md px-1.5 py-0.5 text-xs text-[var(--color-text-secondary)] transition-colors hover:text-[var(--color-text-primary)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-border-focus)]"
                          onClick={() =>
                            setExpandedEntries((prev) => ({ ...prev, [entry.id]: true }))
                          }
                        >
                          {omitted > 0
                            ? t("folder.history.showMoreFilesTotal", { total: entry.file_count })
                            : t("folder.history.showMoreFiles", { count: hiddenLoaded })}
                        </button>
                      )}

                      {filesExpanded && (omitted > 0 || collapsible) && (
                        <div className="flex flex-wrap items-center gap-3 px-1.5 text-xs text-[var(--color-text-secondary)]">
                          {omitted > 0 && (
                            <p>{t("folder.history.moreFiles", { count: omitted })}</p>
                          )}
                          {collapsible && (
                            <button
                              type="button"
                              className="rounded-md py-0.5 transition-colors hover:text-[var(--color-text-primary)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-border-focus)]"
                              onClick={() =>
                                setExpandedEntries((prev) => ({ ...prev, [entry.id]: false }))
                              }
                            >
                              {t("folder.history.collapseFiles")}
                            </button>
                          )}
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}

            {nextCursor !== null && (
              <div className="flex justify-center pt-1">
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  disabled={loadingMore || loading}
                  onClick={() => void loadHistory("more", { before: nextCursor })}
                >
                  {loadingMore && (
                    <LoaderCircle
                      aria-hidden="true"
                      size={13}
                      className="mr-1.5 motion-safe:animate-spin"
                    />
                  )}
                  {t("folder.history.loadMore")}
                </Button>
              </div>
            )}
          </div>
        </Reveal>
      </div>
    </div>
  );
}
