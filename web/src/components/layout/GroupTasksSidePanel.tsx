import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  openTaskConversation,
  useTaskView,
  useTaskViewStore,
} from "../../features/taskView/taskViewStore";
import { useGroupTaskIndex } from "../../hooks/chat/useGroupTaskIndex";
import { classNames } from "../../utils/classNames";
import { ClipboardIcon, SearchIcon } from "../Icons";
import { SidePanelButton, SidePanelHeader } from "./SidePanelHeader";

/**
 * 聊天区右侧的活跃任务面板（复用现有 ResizableSidePanel / MobilePresentationSurface）：
 * - 仅在面板打开时按需拉取任务索引，平时收起不挤占聊天区；
 * - 顶部固定「全部消息」入口，随时一步退回总览；
 * - 点击任意活跃任务切到该任务对话流（发消息自动归属），再点一次退出。
 */
export function GroupTasksSidePanel({
  groupId,
  onClose,
  onOpenBoard,
}: {
  groupId: string;
  onClose: () => void;
  onOpenBoard?: () => void;
}) {
  const { t } = useTranslation("chat");
  const taskIndex = useGroupTaskIndex(groupId, Boolean(groupId));
  const activeView = useTaskView(groupId);
  const [query, setQuery] = useState("");

  const activeTasks = useMemo(
    () => taskIndex.entries.filter((entry) => entry.status === "active"),
    [taskIndex.entries],
  );
  const normalizedQuery = query.trim().toLowerCase();
  const filteredTasks = useMemo(() => {
    if (!normalizedQuery) return activeTasks;
    return activeTasks.filter(
      (task) =>
        task.id.toLowerCase().includes(normalizedQuery) ||
        task.title.toLowerCase().includes(normalizedQuery),
    );
  }, [activeTasks, normalizedQuery]);

  const handleReturnAll = () => {
    useTaskViewStore.getState().close();
  };

  return (
    <div
      className="flex min-h-0 min-w-0 flex-1 flex-col bg-[var(--color-bg-secondary)]"
      data-group-tasks-panel={groupId}
    >
      <SidePanelHeader
        title={t("tasksPanel.title")}
        subtitle={
          taskIndex.ready ? t("tasksPanel.activeCount", { count: activeTasks.length }) : undefined
        }
        onClose={onClose}
        closeLabel={t("tasksPanel.hide")}
      >
        {onOpenBoard ? (
          <SidePanelButton title={t("tasksPanel.openBoard")} onClick={onOpenBoard}>
            <ClipboardIcon size={15} aria-hidden="true" />
          </SidePanelButton>
        ) : null}
      </SidePanelHeader>

      <div className="shrink-0 space-y-1.5 border-b border-[var(--glass-border-subtle)] px-2.5 py-2">
        <button
          type="button"
          data-tasks-panel-all
          aria-current={!activeView ? "page" : undefined}
          onClick={handleReturnAll}
          className={classNames(
            "flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--color-border-focus)]",
            !activeView
              ? "bg-[var(--color-sidebar-item-active)] font-medium text-[var(--color-text-primary)]"
              : "text-[var(--color-text-secondary)] hover:bg-[var(--color-sidebar-item-hover)] hover:text-[var(--color-text-primary)]",
          )}
        >
          <span>{t("tasksPanel.allMessages")}</span>
          {activeView ? (
            <span className="text-[11px] text-[var(--color-text-tertiary)]">
              {t("tasksPanel.backToAll")}
            </span>
          ) : null}
        </button>

        {activeTasks.length > 6 ? (
          <div className="relative">
            <SearchIcon
              size={13}
              className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-[var(--color-text-tertiary)]"
              aria-hidden="true"
            />
            <input
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t("tasksPanel.filterPlaceholder")}
              aria-label={t("tasksPanel.filterPlaceholder")}
              data-tasks-panel-filter
              className="h-7 w-full rounded-md border border-[var(--glass-border-subtle)] bg-[var(--color-bg-primary)] pl-7 pr-2 text-xs text-[var(--color-text-primary)] placeholder:text-[var(--color-text-tertiary)] focus:border-[var(--color-border-focus)] focus:outline-none"
            />
          </div>
        ) : null}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-2 py-2">
        {!taskIndex.ready ? (
          <div className="px-2 py-6 text-center text-xs text-[var(--color-text-tertiary)]">
            {t("taskView.loading")}
          </div>
        ) : activeTasks.length === 0 ? (
          <div className="px-3 py-8 text-center">
            <p className="text-xs text-[var(--color-text-tertiary)]">{t("tasksPanel.empty")}</p>
            {onOpenBoard ? (
              <button
                type="button"
                onClick={onOpenBoard}
                className="mt-2 text-xs text-[var(--color-text-secondary)] underline underline-offset-2 hover:text-[var(--color-text-primary)]"
              >
                {t("tasksPanel.openBoard")}
              </button>
            ) : null}
          </div>
        ) : filteredTasks.length === 0 ? (
          <div className="px-3 py-6 text-center text-xs text-[var(--color-text-tertiary)]">
            {t("tasksPanel.noMatch")}
          </div>
        ) : (
          <div className="space-y-0.5" role="list" aria-label={t("tasksPanel.title")}>
            {filteredTasks.map((task) => {
              const selected = activeView?.taskId === task.id;
              return (
                <button
                  key={task.id}
                  type="button"
                  role="listitem"
                  data-tasks-panel-item={task.id}
                  aria-current={selected ? "page" : undefined}
                  title={task.title ? `${task.id} · ${task.title}` : task.id}
                  onClick={() => {
                    if (selected) {
                      useTaskViewStore.getState().close();
                    } else {
                      openTaskConversation(groupId, task.id, task.title);
                    }
                  }}
                  className={classNames(
                    "group/task flex w-full min-w-0 items-start gap-2 rounded-lg px-2.5 py-2 text-left text-xs transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--color-border-focus)]",
                    selected
                      ? "bg-[var(--color-sidebar-item-active)] font-medium text-[var(--color-text-primary)]"
                      : "text-[var(--color-text-secondary)] hover:bg-[var(--color-sidebar-item-hover)] hover:text-[var(--color-text-primary)]",
                  )}
                >
                  <span
                    className={classNames(
                      "mt-0.5 shrink-0 font-mono text-[11px] tabular-nums",
                      selected
                        ? "text-[var(--color-text-primary)]"
                        : "text-[var(--color-text-tertiary)] group-hover/task:text-[var(--color-text-secondary)]",
                    )}
                  >
                    {task.id}
                  </span>
                  <span className="min-w-0 flex-1 line-clamp-2 leading-4">
                    {task.title || task.id}
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
