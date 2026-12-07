import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { sendMessage } from "../../services/api/context";
import { fetchLedgerTail } from "../../services/api/messaging";
import type { ChatMessageData, LedgerEvent } from "../../types";
import { newClientId } from "../../utils/clientId";
import { useAge } from "./useAge";
import type { BoardTask } from "./useTaskOverviewData";

/** Extract meaningful tokens from task id/title/active step to rank relevant chat messages. */
function taskKeywords(taskId: string, title: string, activeStep: string): string[] {
  const raw = `${taskId} ${title} ${activeStep}`;
  const tokens = raw
    .split(/[\s\-_/:：,，。、「」『』（）()【】\[\]·|]+/)
    .map((s) => s.trim().toLowerCase())
    .filter((s) => s.length >= 2);
  return [...new Set(tokens)];
}

function relevanceScore(text: string, taskId: string, keywords: string[]): number {
  const lower = text.toLowerCase();
  let score = 0;
  if (taskId && lower.includes(taskId.toLowerCase())) score += 5;
  for (const kw of keywords) {
    if (lower.includes(kw)) score += 1;
  }
  return score;
}

/**
 * Centered two-column task modal on the task board:
 * Left: spotlight on current step/blocker + notes + steps (completed items collapsed by default).
 * Right: task-relevant conversation context (bubbles, expandable).
 * Bottom: direct decision composer.
 */
export function TaskDetailDrawer({
  entry,
  groupTitle,
  readOnly,
  onClose,
  onOpenGroup,
  onOpenForm,
}: {
  entry: BoardTask;
  groupTitle: string;
  readOnly: boolean;
  onClose: () => void;
  onOpenGroup: (groupId: string) => void;
  onOpenForm?: (groupId: string, taskId: string) => void;
}) {
  const { t } = useTranslation("layout");
  const age = useAge();
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const { task } = entry;
  const [rawChats, setRawChats] = useState<LedgerEvent[]>([]);
  const [loadingChat, setLoadingChat] = useState(true);
  const [showDoneSteps, setShowDoneSteps] = useState(false);
  const [expandedMsgIds, setExpandedMsgIds] = useState<Record<string, boolean>>({});
  const [decision, setDecision] = useState("");
  const [sending, setSending] = useState(false);
  const [sentNote, setSentNote] = useState("");
  const [sendError, setSendError] = useState(false);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    const controller = new AbortController();
    let stopped = false;
    setLoadingChat(true);
    setRawChats([]);
    setShowDoneSteps(false);
    setExpandedMsgIds({});
    setDecision("");
    setSentNote("");
    setSendError(false);

    const load = async () => {
      const tail = await fetchLedgerTail(entry.groupId, 40, {
        includeStatuses: false,
        signal: controller.signal,
      }).catch(() => null);
      if (stopped) return;
      if (tail?.ok) {
        const chats = tail.result.events
          .filter((ev) => ev.kind === "chat.message")
          .filter((ev) => String(((ev.data ?? {}) as ChatMessageData).text || "").trim());
        setRawChats(chats);
      }
      setLoadingChat(false);
    };
    void load();
    return () => {
      stopped = true;
      controller.abort();
    };
  }, [entry.groupId, task.id]);

  const checklist = useMemo(
    () => (task.checklist ?? []).filter((item) => String(item.text || "").trim()),
    [task.checklist],
  );
  const doneSteps = checklist.filter((item) => item.status === "done");
  const openSteps = checklist.filter((item) => item.status !== "done");
  const currentStep =
    openSteps.find((item) => item.status === "in_progress") ?? openSteps[0] ?? null;

  const { contextChats, hasMatched } = useMemo(() => {
    if (rawChats.length === 0) return { contextChats: [], hasMatched: false };
    const kws = taskKeywords(task.id, task.title || "", currentStep?.text || "");
    const scored = rawChats.map((ev, idx) => {
      const text = String(((ev.data ?? {}) as ChatMessageData).text || "");
      return { ev, idx, score: relevanceScore(text, task.id, kws) };
    });
    const matched = scored.filter((item) => item.score >= 2);
    if (matched.length > 0) {
      // Keep the most recent relevant messages in chronological order (newest at bottom like chat).
      const picked = matched.slice(-6).map((item) => ({ ev: item.ev, relevant: true }));
      return { contextChats: picked, hasMatched: true };
    }
    // Fallback: latest 6 messages in the group in chronological order.
    return {
      contextChats: rawChats.slice(-6).map((ev) => ({ ev, relevant: false })),
      hasMatched: false,
    };
  }, [rawChats, task.id, task.title, currentStep?.text]);

  const reason =
    entry.waitingOn === "user"
      ? t("overview.tasks.waitingUser")
      : entry.waitingOn === "actor"
        ? t("overview.tasks.waitingActor")
        : entry.waitingOn === "external"
          ? t("overview.tasks.waitingExternal")
          : entry.blockedBy.length
            ? t("overview.tasks.blockedBy", { ids: entry.blockedBy.join(", ") })
            : "";

  const quickDecisions = [
    t("overview.tasks.drawer.quickContinue"),
    t("overview.tasks.drawer.quickFollowRec"),
    t("overview.tasks.drawer.quickPause"),
    t("overview.tasks.drawer.quickStatus"),
  ];

  const submit = async (raw: string) => {
    const body = raw.trim();
    if (!body || sending || readOnly) return;
    setSending(true);
    setSendError(false);
    setSentNote("");
    const header = `[${task.id}: ${task.title || task.id}]`;
    const fullText = `${header}\n${body}`;
    const to = task.assignee ? [task.assignee] : [];
    const response = await sendMessage(
      entry.groupId,
      fullText,
      to,
      undefined,
      "send",
      newClientId(),
    ).catch(() => null);
    setSending(false);
    if (!response?.ok) {
      setSendError(true);
      return;
    }
    setDecision("");
    setSentNote(
      task.assignee
        ? t("overview.tasks.drawer.sentToAssignee", { group: groupTitle, assignee: task.assignee })
        : t("overview.tasks.drawer.sentToGroup", { group: groupTitle }),
    );
  };

  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/55 p-4 backdrop-blur-[3px] sm:p-6"
      onClick={onClose}
      data-task-drawer-backdrop
    >
      <section
        role="dialog"
        aria-modal="true"
        aria-label={task.title || task.id}
        className="flex max-h-[86vh] w-full max-w-[960px] flex-col overflow-hidden rounded-[20px]"
        onClick={(event) => event.stopPropagation()}
        data-task-drawer
      >
        <header
          className="flex shrink-0 flex-wrap items-center gap-2 px-6 py-4"
          data-task-drawer-header
        >
          <span
            className="rounded-md px-2 py-0.5 font-mono text-[11px] font-medium"
            data-board-group
          >
            {task.id}
          </span>
          <span className="max-w-[14rem] truncate rounded-full px-2.5 py-0.5 text-xs" data-board-group>
            {groupTitle}
          </span>
          <span
            className="rounded-full px-2.5 py-0.5 text-[11px] font-medium"
            data-task-drawer-status={entry.column}
          >
            {t(`overview.tasks.columns.${entry.column}`)}
            {reason ? ` · ${reason}` : ""}
          </span>
          <span className="text-xs text-[var(--color-text-tertiary)]">
            {task.assignee || t("overview.tasks.unassigned")}
            {task.updated_at ? ` · ${t("overview.tasks.since", { age: age(task.updated_at) })}` : ""}
          </span>

          <div className="ml-auto flex shrink-0 items-center gap-3 text-xs">
            <button
              type="button"
              onClick={() => onOpenGroup(entry.groupId)}
              className="text-[var(--color-accent-secondary)] hover:underline"
              data-task-drawer-open-group
            >
              {t("overview.openInGroup")} ›
            </button>
            {onOpenForm ? (
              <button
                type="button"
                onClick={() => onOpenForm(entry.groupId, task.id)}
                className="text-[var(--color-text-tertiary)] hover:text-[var(--color-text-primary)]"
                data-task-drawer-open-form
              >
                {t("overview.tasks.drawer.editForm")}
              </button>
            ) : null}
            <button
              type="button"
              onClick={onClose}
              aria-label={t("overview.ask.close")}
              className="rounded-lg px-2 py-1 text-[var(--color-text-tertiary)] hover:text-[var(--color-text-primary)]"
              data-task-drawer-close
            >
              ✕
            </button>
          </div>
        </header>

        <div className="grid min-h-0 flex-1 overflow-y-auto md:grid-cols-[1.08fr_0.92fr] md:overflow-hidden">
          {/* Left column: title, current spotlight, background notes, streamlined steps */}
          <div className="flex min-h-0 flex-col gap-4 px-6 py-5 md:overflow-y-auto" data-task-modal-left>
            <div>
              <h2 className="text-[19px] font-semibold leading-snug text-[var(--color-text-primary)]">
                {task.title || task.id}
              </h2>

              {currentStep && entry.column !== "done" ? (
                <div
                  className="mt-3 flex items-start gap-2.5 rounded-xl px-3.5 py-2.5 text-[13px]"
                  data-task-spotlight
                >
                  <span className="mt-[2px] shrink-0 text-[11px]" aria-hidden="true" data-task-step-icon="in_progress">
                    ●
                  </span>
                  <div className="min-w-0 flex-1">
                    <span className="mr-2 text-[11px] font-medium uppercase tracking-wide opacity-75">
                      {t("overview.tasks.drawer.nowDoing")}
                    </span>
                    <span className="font-medium text-[var(--color-text-primary)]">
                      {currentStep.text}
                    </span>
                  </div>
                </div>
              ) : null}
            </div>

            {task.outcome ? (
              <section className="grid gap-1.5" data-task-drawer-section>
                <h3 className="text-xs font-medium text-[var(--color-text-tertiary)]">
                  {t("overview.tasks.drawer.outcome")}
                </h3>
                <p
                  className="whitespace-pre-wrap break-words rounded-xl px-3.5 py-3 text-[13px] leading-[1.65]"
                  data-task-drawer-card
                >
                  {task.outcome}
                </p>
              </section>
            ) : null}

            <section className="grid gap-1.5" data-task-drawer-section>
              <h3 className="text-xs font-medium text-[var(--color-text-tertiary)]">
                {t("overview.tasks.drawer.context")}
              </h3>
              {task.notes ? (
                <p
                  className="whitespace-pre-wrap break-words rounded-xl px-3.5 py-3 text-[13px] leading-[1.65]"
                  data-task-drawer-card
                >
                  {task.notes}
                </p>
              ) : (
                <p className="text-xs text-[var(--color-text-tertiary)]">
                  {t("overview.tasks.drawer.noNotes")}
                </p>
              )}
            </section>

            {checklist.length > 0 ? (
              <section className="grid gap-2" data-task-drawer-section>
                <div className="flex items-center gap-2">
                  <h3 className="text-xs font-medium text-[var(--color-text-tertiary)]">
                    {t("overview.tasks.drawer.steps")}
                  </h3>
                  <span className="ml-auto text-[11.5px] text-[var(--color-text-tertiary)]">
                    {entry.checklistDone}/{entry.checklistTotal}
                  </span>
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full" data-board-bar>
                  <span
                    className="block h-full rounded-full"
                    style={{ width: `${(entry.checklistDone / entry.checklistTotal) * 100}%` }}
                  />
                </div>
                <div className="grid gap-2 rounded-xl p-3.5" data-task-drawer-card data-task-drawer-steps>
                  {openSteps.length > 0 ? (
                    <ul className="grid gap-2">
                      {openSteps.map((item, index) => {
                        const st = item.status || "pending";
                        return (
                          <li
                            key={item.id || `open:${index}:${item.text}`}
                            className="flex items-start gap-2.5 text-[13px] leading-snug"
                            data-task-step={st}
                          >
                            <span
                              className="mt-[2px] shrink-0 text-xs"
                              aria-hidden="true"
                              data-task-step-icon={st}
                            >
                              {st === "in_progress" ? "●" : "○"}
                            </span>
                            <span className="min-w-0 flex-1 break-words">{item.text}</span>
                          </li>
                        );
                      })}
                    </ul>
                  ) : null}

                  {doneSteps.length > 0 ? (
                    <div className={openSteps.length > 0 ? "pt-2" : ""} data-task-done-fold={openSteps.length > 0 ? "bordered" : undefined}>
                      <button
                        type="button"
                        onClick={() => setShowDoneSteps((v) => !v)}
                        className="flex items-center gap-1.5 text-xs text-[var(--color-text-tertiary)] hover:text-[var(--color-text-primary)]"
                        data-task-done-toggle
                      >
                        <span>{showDoneSteps ? "▾" : "▸"}</span>
                        <span>{t("overview.tasks.drawer.doneStepsCount", { count: doneSteps.length })}</span>
                      </button>
                      {showDoneSteps ? (
                        <ul className="mt-2 grid gap-1.5">
                          {doneSteps.map((item, index) => (
                            <li
                              key={item.id || `done:${index}:${item.text}`}
                              className="flex items-start gap-2.5 text-[12.5px] leading-snug"
                              data-task-step="done"
                            >
                              <span
                                className="mt-[1px] shrink-0 text-xs"
                                aria-hidden="true"
                                data-task-step-icon="done"
                              >
                                ✓
                              </span>
                              <span className="min-w-0 flex-1 break-words">{item.text}</span>
                            </li>
                          ))}
                        </ul>
                      ) : null}
                    </div>
                  ) : null}
                </div>
              </section>
            ) : null}
          </div>

          {/* Right column: task-relevant conversation stream */}
          <div className="flex min-h-0 flex-col gap-3 px-6 py-5 md:overflow-y-auto" data-task-modal-right>
            <div className="flex items-center gap-2">
              <h3 className="text-xs font-medium text-[var(--color-text-tertiary)]">
                {hasMatched
                  ? t("overview.tasks.drawer.relatedChat")
                  : t("overview.tasks.drawer.recentChat")}
              </h3>
              {hasMatched ? (
                <span className="rounded-full px-2 py-px text-[10.5px]" data-overview-runtime-tag="primary">
                  {t("overview.tasks.drawer.matchedBadge", { count: contextChats.length })}
                </span>
              ) : null}
            </div>

            {loadingChat ? (
              <p className="text-xs text-[var(--color-text-tertiary)]">{t("overview.loading")}</p>
            ) : contextChats.length === 0 ? (
              <p className="text-xs text-[var(--color-text-tertiary)]">
                {t("overview.tasks.drawer.noRecentChat")}
              </p>
            ) : (
              <ul className="grid gap-2.5" data-task-drawer-chat>
                {contextChats.map(({ ev }) => {
                  const id = String(ev.id);
                  const isUser = ev.by === "user";
                  const text = String(((ev.data ?? {}) as ChatMessageData).text || "").trim();
                  const isLong = text.length > 180 || text.split("\n").length > 4;
                  const expanded = !!expandedMsgIds[id];
                  return (
                    <li
                      key={id}
                      className="rounded-xl px-3.5 py-2.5 text-[12.5px] leading-[1.6]"
                      data-task-chat-bubble={isUser ? "user" : "agent"}
                    >
                      <div className="mb-1 flex items-center gap-2 text-[11px] text-[var(--color-text-tertiary)]">
                        <span className="font-medium text-[var(--color-text-primary)]">
                          {isUser ? t("overview.tasks.drawer.you") : String(ev.by || "")}
                        </span>
                        {ev.ts ? <span>· {age(String(ev.ts))}</span> : null}
                      </div>
                      <p
                        className={`whitespace-pre-wrap break-words text-[var(--color-text-secondary)] ${
                          isLong && !expanded ? "line-clamp-4" : ""
                        }`}
                      >
                        {text}
                      </p>
                      {isLong ? (
                        <button
                          type="button"
                          onClick={() =>
                            setExpandedMsgIds((prev) => ({ ...prev, [id]: !prev[id] }))
                          }
                          className="mt-1 text-[11px] text-[var(--color-accent-secondary)] hover:underline"
                        >
                          {expanded ? t("overview.ask.collapse") : t("overview.ask.expand")}
                        </button>
                      ) : null}
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        </div>

        <footer className="shrink-0 px-6 py-3.5" data-task-drawer-footer>
          <div className="mb-2 flex flex-wrap items-center gap-1.5">
            {quickDecisions.map((label) => (
              <button
                key={label}
                type="button"
                disabled={readOnly || sending}
                onClick={() => {
                  setDecision(label);
                  inputRef.current?.focus();
                }}
                className="rounded-full border px-2.5 py-0.5 text-[11.5px]"
                data-overview-ask-chip
              >
                {label}
              </button>
            ))}
          </div>
          <div className="flex items-end gap-2.5">
            <textarea
              ref={inputRef}
              rows={2}
              value={decision}
              disabled={readOnly || sending}
              onChange={(event) => setDecision(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
                  event.preventDefault();
                  void submit(decision);
                }
              }}
              placeholder={t("overview.tasks.drawer.placeholder", {
                target: task.assignee || groupTitle,
              })}
              className="min-h-[48px] flex-1 resize-none rounded-xl px-3.5 py-2 text-[13.5px] leading-5 outline-none"
              data-task-drawer-input
            />
            <button
              type="button"
              disabled={readOnly || sending || !decision.trim()}
              onClick={() => void submit(decision)}
              className="h-[48px] shrink-0 rounded-xl px-4 text-xs font-medium"
              data-task-drawer-send
            >
              {sending ? t("overview.sending") : t("overview.tasks.drawer.sendDecision")}
            </button>
          </div>
          {sentNote ? (
            <p className="mt-1.5 text-xs" data-overview-calm data-task-drawer-sent>
              {sentNote}
            </p>
          ) : null}
          {sendError ? (
            <p className="mt-1.5 text-xs text-[var(--color-accent-danger)]">
              {t("overview.sendFailed")}
            </p>
          ) : null}
        </footer>
      </section>
    </div>
  );
}
