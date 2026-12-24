import type { Ref } from "react";
import { ListTodo } from "lucide-react";
import { useTranslation } from "react-i18next";
import { classNames } from "../../utils/classNames";
import { LcdIcon } from "../Icons";

type Props = {
  ref?: Ref<HTMLButtonElement>;
  active: boolean;
  /** 当前消息区正处于某个任务分轨视图中，收起面板时给出克制圆点提示。 */
  hasActiveTaskView?: boolean;
  onToggle: () => void;
};

/** 顶栏右侧活跃任务面板开关，与工作区文件按钮沿用同一套视觉尺寸与交互态。 */
export function GroupTasksTrigger({ ref, active, hasActiveTaskView = false, onToggle }: Props) {
  const { t } = useTranslation("chat");
  const label = active ? t("tasksPanel.hide") : t("tasksPanel.show");

  return (
    <button
      ref={ref}
      type="button"
      onClick={onToggle}
      title={label}
      aria-label={label}
      aria-expanded={active}
      data-group-tasks-toggle="true"
      className={classNames(
        "relative flex h-8 w-8 pointer-coarse:h-10 pointer-coarse:w-10 shrink-0 items-center justify-center rounded-md px-2 text-sm font-medium hover:bg-[var(--glass-tab-bg)] focus-visible:outline-2 focus-visible:outline-offset-2",
        active
          ? "bg-[var(--color-bg-primary)] text-[var(--color-text-primary)] ring-1 ring-inset ring-[var(--glass-tab-border-active)]"
          : "text-[var(--color-text-tertiary)] hover:text-[var(--color-text-primary)]",
      )}
    >
      <LcdIcon
        icon={ListTodo}
        glyph="clipboard"
        size={18}
        strokeWidth={1.35}
        className="shrink-0"
        aria-hidden="true"
      />
      {!active && hasActiveTaskView ? (
        <span
          data-status-dot="active"
          className="absolute right-1.5 top-1.5 h-1.5 w-1.5 rounded-full bg-[var(--color-accent-primary)]"
          aria-hidden="true"
        />
      ) : null}
    </button>
  );
}
