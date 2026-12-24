import type { HTMLAttributes, ReactNode } from "react";
import { classNames } from "../../utils/classNames";
import { ActorAvatar, type ActorAvatarProps } from "../ActorAvatar";
import { ScrollFade } from "../ScrollFade";

type HeaderProps = HTMLAttributes<HTMLDivElement> &
  Pick<ActorAvatarProps, "isDark" | "runtime" | "avatarUrl" | "avatarBadge"> & {
    name: string;
    nameId?: string;
    badge?: ReactNode;
    status: ReactNode;
    mobileDetails?: ReactNode;
    details?: ReactNode;
    actions?: ReactNode;
  };

export function TerminalHeader({
  isDark,
  runtime,
  avatarUrl,
  avatarBadge,
  name,
  nameId,
  badge,
  status,
  mobileDetails,
  details,
  actions,
  className,
  ...props
}: HeaderProps) {
  return (
    <div
      {...props}
      className={classNames(
        "shrink-0 border-b px-4 py-2 sm:px-5",
        isDark
          ? "border-white/8 bg-[linear-gradient(180deg,rgba(255,255,255,0.025),rgba(255,255,255,0.01))]"
          : "border-black/6 bg-[linear-gradient(180deg,rgba(255,255,255,0.96),rgba(248,250,252,0.88))]",
        className,
      )}
    >
      <div className="flex items-center justify-between gap-4">
        <div className="flex min-w-0 items-center gap-4">
          <ActorAvatar
            avatarUrl={avatarUrl}
            avatarBadge={avatarBadge}
            runtime={runtime}
            title={name}
            isDark={isDark}
            sizeClassName="h-8 w-8 sm:h-9 sm:w-9"
            textClassName="text-xs"
            className="lcd-tile"
          />
          <div className="flex min-w-0 items-center gap-3">
            <div className="min-w-0">
              <div className="flex min-w-0 items-center gap-2">
                <span
                  id={nameId}
                  className="min-w-0 truncate font-semibold text-[var(--color-text-primary)]"
                  title={name}
                >
                  {name}
                </span>
                {badge}
              </div>
              <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-[var(--color-text-tertiary)]">
                {status}
              </div>
              {mobileDetails}
            </div>
            {details}
          </div>
        </div>
        {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
      </div>
    </div>
  );
}

export function TerminalActionBar({
  children,
  compact = false,
}: {
  children: ReactNode;
  compact?: boolean;
}) {
  return (
    <ScrollFade
      className="glass-header terminal-actions shrink-0 select-none border-t border-t-[var(--glass-border-subtle)]"
      innerClassName={classNames(
        "flex items-center",
        compact ? "gap-1.5 px-2.5 py-1.5" : "gap-2 px-4 py-3 sm:px-5",
      )}
      fadeWidth={20}
    >
      {children}
    </ScrollFade>
  );
}
