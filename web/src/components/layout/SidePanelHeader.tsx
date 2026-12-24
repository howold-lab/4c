import type { ComponentPropsWithRef, ReactNode } from "react";
import { X } from "lucide-react";
import { LcdIcon } from "../Icons";
import { classNames } from "../../utils/classNames";

export function SidePanelButton({
  title,
  className,
  ...props
}: ComponentPropsWithRef<"button"> & { title: string }) {
  return (
    <button
      type="button"
      title={title}
      aria-label={title}
      {...props}
      className={classNames(
        "flex h-8 w-8 md:h-7 md:w-7 max-sm:h-11 max-sm:w-11 shrink-0 items-center justify-center rounded-md text-[var(--color-text-tertiary)] transition-colors hover:bg-[var(--glass-tab-bg)] hover:text-[var(--color-text-primary)] focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 disabled:opacity-40 [&_svg]:h-4 [&_svg]:w-4",
        className,
      )}
    />
  );
}

export function SidePanelHeader({
  title,
  subtitle,
  headingContent,
  children,
  onClose,
  closeLabel,
}: {
  title: string;
  subtitle?: string;
  headingContent?: ReactNode;
  children?: ReactNode;
  onClose?: () => void;
  closeLabel: string;
}) {
  return (
    <div
      className={classNames(
        "flex min-h-11 md:min-h-10 shrink-0 gap-1 border-b border-[var(--glass-border-subtle)] px-2.5 py-1",
        // A heading with a second line (tabs over a path) keeps the keys on the first line.
        headingContent ? "items-start [&>button]:sm:mt-0.5" : "items-center",
      )}
      data-side-panel-header
    >
      <div className="min-w-0 flex-1 px-0.5">
        <h2
          className={
            headingContent
              ? "sr-only"
              : "truncate text-[13px] font-semibold text-[var(--color-text-primary)]"
          }
          title={headingContent ? undefined : title}
        >
          {title}
        </h2>
        {headingContent}
        {subtitle && (
          <p className="truncate text-xs text-[var(--color-text-tertiary)]" title={subtitle}>
            {subtitle}
          </p>
        )}
      </div>
      {children}
      {onClose && (
        <SidePanelButton title={closeLabel} onClick={onClose}>
          <LcdIcon icon={X} glyph="close" />
        </SidePanelButton>
      )}
    </div>
  );
}
