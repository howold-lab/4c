import { useLayoutEffect, useRef } from "react";
import { Trans, useTranslation } from "react-i18next";
import { BellIcon } from "../../components/Icons";
import { buttonVariants } from "../../components/ui/button-variants";
import { framedTouchTextKey } from "../../components/ui/toolbarKey";
import { useModalStore } from "../../stores/useModalStore";

/**
 * Enabling stays in settings, where the permission and subscription steps
 * each run from the user's own click.
 */
export function NotificationPrompt({
  onDismiss,
  restoreFocus,
}: {
  onDismiss: () => void;
  restoreFocus: () => void;
}) {
  const { t } = useTranslation("chat");
  const openSettingsTarget = useModalStore((state) => state.openSettingsTarget);
  const rootRef = useRef<HTMLDivElement>(null);
  const restoreFocusRef = useRef(restoreFocus);
  useLayoutEffect(() => {
    restoreFocusRef.current = restoreFocus;
  });
  useLayoutEffect(() => {
    const root = rootRef.current;
    return () => {
      // However the offer goes away (Not now, turning notifications on, or the
      // last request being answered elsewhere), focus inside it moves on
      // instead of falling back to the page. Focus elsewhere stays put.
      if (root?.contains(document.activeElement)) restoreFocusRef.current();
    };
  }, []);
  return (
    <div ref={rootRef} className="flex-shrink-0 px-2 pb-1.5 sm:px-2.5" data-notification-prompt>
      {/* The buttons move below the text when both do not fit on one line. */}
      <div className="chat-reading-width mx-auto flex max-w-5xl flex-wrap items-center justify-end gap-x-2.5 gap-y-1.5 rounded-xl border border-[var(--color-border-primary)] bg-[var(--color-bg-elevated)] px-3 py-2 text-xs leading-5 text-[var(--color-text-primary)] shadow-sm sm:gap-x-3 sm:text-sm">
        <p
          className="flex min-w-0 flex-[1_1_13rem] items-start gap-2 sm:gap-2.5"
          data-notification-copy
        >
          <BellIcon
            size={16}
            className="mt-0.5 shrink-0 sm:mt-px sm:h-[18px] sm:w-[18px]"
            aria-hidden="true"
          />
          <span className="min-w-0">
            <Trans
              i18nKey="notificationPrompt.text"
              ns="chat"
              components={[<strong key="lead" className="font-semibold" />]}
            />
          </span>
        </p>
        <div className="flex shrink-0 items-center gap-1.5">
          <button
            type="button"
            className={`${buttonVariants({ size: "sm" })} whitespace-nowrap ${framedTouchTextKey}`}
            onClick={() => openSettingsTarget({ scope: "global", tab: "notifications" })}
          >
            {t("notificationPrompt.enable")}
          </button>
          <button
            type="button"
            className={`${buttonVariants({ variant: "ghost", size: "sm" })} whitespace-nowrap ${framedTouchTextKey}`}
            onClick={onDismiss}
            data-lcd-key
          >
            {t("notificationPrompt.dismiss")}
          </button>
        </div>
      </div>
    </div>
  );
}
