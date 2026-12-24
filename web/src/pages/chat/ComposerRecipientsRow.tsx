import { useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";

import { CloseIcon } from "../../components/Icons";
import { ScrollFade } from "../../components/ScrollFade";
import { useActorDisplayNameMap } from "../../hooks/useActorDisplayName";
import type { Actor, SharedGroupPerson, SharedGroupAgent } from "../../types";
import { classNames } from "../../utils/classNames";
import { CHET_SELECTOR } from "../../utils/chetIdentity";
import { RecipientPopover } from "./RecipientPopover";
import { useRecipientPopover } from "./useRecipientPopover";

interface ComposerRecipientsRowProps {
  isDark: boolean;
  isSmallScreen: boolean;
  selectedGroupId: string;
  busy: string;
  actors: Actor[];
  sharedPeople?: SharedGroupPerson[];
  sharedAgents?: SharedGroupAgent[];
  sharedNames?: ReadonlyMap<string, string>;
  allowChet?: boolean;
  selectedGroupActorsHydrating?: boolean;
  toTokens: string[];
  unavailableRecipients?: string[];
  onToggleRecipient: (token: string) => void;
  onClearRecipients: () => void;
}

export function ComposerRecipientsRow({
  isDark,
  isSmallScreen,
  selectedGroupId,
  busy,
  actors,
  sharedPeople = [],
  sharedAgents = [],
  sharedNames,
  allowChet = false,
  selectedGroupActorsHydrating,
  toTokens,
  unavailableRecipients = [],
  onToggleRecipient,
  onClearRecipients,
}: ComposerRecipientsRowProps) {
  const { t } = useTranslation("chat");
  const names = useActorDisplayNameMap(actors);
  const sharedChat = !!sharedNames;
  const local = sharedChat ? actors.filter((a) => a.enabled !== false && !a.internal_kind) : actors;
  const selectors = [
    "@all",
    "@foreman",
    "@peers",
    ...(allowChet || toTokens.includes(CHET_SELECTOR) ? [CHET_SELECTOR] : []),
  ];
  const remoteIds = new Set(sharedAgents.map((agent) => agent.id));
  // Keep this device's shortcuts in reach even when many other people join.
  // Remote agents picked from the drawer or @ menu stay visible until deselected.
  const otherRecipients = sharedNames
    ? toTokens
        .filter(
          (id) =>
            !id.startsWith("user:") && !selectors.includes(id) && !local.some((a) => a.id === id),
        )
        .map((id) => ({ id, name: sharedNames.get(id) || id }))
    : sharedPeople.flatMap(({ handle, name }) =>
        sharedAgents
          .filter((a) => a.handle === handle)
          .map((a) => ({ id: a.id, name: [a.title || a.id, name || handle].join(" · ") })),
      );
  const popover = useRecipientPopover({ isSmallScreen });
  const row = useRef<HTMLDivElement | null>(null);
  const lastSelected = useRef<HTMLButtonElement | null>(null);
  const fadeWidth = 20;
  useLayoutEffect(() => {
    if (sharedChat && toTokens.length === 0) {
      const port = row.current?.querySelector<HTMLElement>(".composer-recipient-scroll");
      if (port) port.scrollLeft = 0;
      lastSelected.current = null;
      return;
    }
    // Selecting from the members panel can put the new recipient offscreen.
    const button =
      lastSelected.current ??
      (toTokens.length === 1
        ? row.current?.querySelector<HTMLButtonElement>('button[aria-pressed="true"]')
        : null);
    lastSelected.current = null;
    if (!button?.isConnected || button.getAttribute("aria-pressed") !== "true") return;
    const scrollPort = button.closest<HTMLElement>(".composer-recipient-scroll");
    if (!scrollPort) return;
    const reveal = () => {
      if (scrollPort.scrollWidth <= scrollPort.clientWidth) return;
      const viewport = scrollPort.getBoundingClientRect();
      const target = button.getBoundingClientRect();
      // A newly shown clear button can shrink this viewport after the click.
      // Move only this scroll port, and leave room for its faded edge.
      if (target.left < viewport.left) {
        const margin =
          target.width > viewport.width
            ? fadeWidth
            : Math.min(fadeWidth, viewport.width - target.width);
        scrollPort.scrollLeft -= viewport.left - target.left + margin;
      } else if (target.width <= viewport.width && target.right > viewport.right) {
        const margin = Math.min(fadeWidth, viewport.width - target.width);
        scrollPort.scrollLeft += target.right - viewport.right + margin;
      }
    };
    reveal();
    if (toTokens.length !== 1 || typeof ResizeObserver === "undefined") return;
    const resize = new ResizeObserver(reveal);
    resize.observe(scrollPort);
    return () => resize.disconnect();
  }, [sharedChat, toTokens]);
  const actorChipDisabled = !selectedGroupId || busy === "send" || !!selectedGroupActorsHydrating;
  const chipBaseClass =
    "touch-target-sm flex h-6 flex-shrink-0 items-center justify-center whitespace-nowrap rounded-lg border px-2 text-xs font-medium leading-none transition-all sm:px-2.5 sm:text-xs";
  const chipActiveClass =
    "border-[var(--preview-selected-border)] bg-[var(--preview-selected-bg)] text-[var(--color-text-primary)] shadow-none";
  const chipInactiveClass =
    "border-transparent bg-transparent text-[var(--color-text-tertiary)] hover:bg-[var(--glass-tab-bg-hover)] hover:text-[var(--color-text-primary)]";
  function toggle(token: string, button: HTMLButtonElement, active: boolean) {
    lastSelected.current = active ? null : button;
    if (sharedChat) popover.hide();
    onToggleRecipient(token);
  }
  const otherButtons = otherRecipients.map(({ id, name }) => {
    const active = toTokens.includes(id);
    return (
      <button
        key={id}
        type="button"
        className={classNames(chipBaseClass, active ? chipActiveClass : chipInactiveClass)}
        onClick={(event) => toggle(id, event.currentTarget, active)}
        disabled={actorChipDisabled}
        aria-pressed={active}
        aria-label={sharedNames ? t("sharedChat.remove", { name: "@" + name }) : undefined}
        title={name || id}
      >
        {sharedNames ? (
          <>
            <span className="max-w-48 truncate">@{name}</span>
            <CloseIcon size={12} aria-hidden="true" />
          </>
        ) : (
          id
        )}
      </button>
    );
  });
  return (
    <div
      role="group"
      aria-label={t("to", "To")}
      ref={row}
      data-composer-recipient-row
      data-shared-chat={sharedChat ? "" : undefined}
      className="relative flex items-center gap-2 px-3 py-1"
    >
      <ScrollFade
        className="min-w-0 flex-1"
        innerClassName="w-full max-w-full composer-recipient-scroll"
        fadeWidth={fadeWidth}
      >
        <div className="flex min-w-max items-center gap-1 transition-opacity">
          <div
            className={classNames(
              "flex items-center gap-1 transition-opacity",
              selectedGroupActorsHydrating ? "opacity-50 pointer-events-none" : "",
            )}
          >
            {unavailableRecipients.map((token) => (
              <button
                key={`unavailable:${token}`}
                className={`${chipBaseClass} border-[var(--color-accent-danger)] text-[var(--color-accent-danger)]`}
                onClick={() => onToggleRecipient(token)}
                disabled={actorChipDisabled}
                aria-label={t("removeUnavailableRecipient", { name: token })}
                title={t("removeUnavailableRecipient", { name: token })}
                data-unavailable-recipient
              >
                <span className="max-w-48 truncate">
                  {t("unavailableRecipient", { name: token })}
                </span>
                <CloseIcon size={12} aria-hidden="true" />
              </button>
            ))}
            {selectors.map((token) => {
              const active = toTokens.includes(token);
              const target = popover.selectorTarget(token);
              return (
                <button
                  key={token}
                  className={classNames(
                    chipBaseClass,
                    active ? chipActiveClass : chipInactiveClass,
                  )}
                  onClick={(event) => toggle(token, event.currentTarget, active)}
                  onMouseEnter={(event) => popover.show(target, event.currentTarget)}
                  onMouseLeave={popover.scheduleHide}
                  onFocus={(event) => popover.show(target, event.currentTarget)}
                  onBlur={popover.scheduleHide}
                  disabled={!selectedGroupId || busy === "send"}
                  aria-pressed={active}
                >
                  <span className="truncate">
                    {sharedNames && active && token === "@all"
                      ? t("sharedChat.everyone", { count: local.length + sharedAgents.length })
                      : token}
                  </span>
                </button>
              );
            })}
            {!sharedChat && otherButtons}
            {local.map((actor) => {
              const id = String(actor.id || "");
              if (!id) return null;
              const name = sharedNames?.get(id) || names.get(id) || id;
              const label = sharedChat
                ? name.startsWith("@")
                  ? name
                  : "@" + name
                : remoteIds.has(name)
                  ? id
                  : name;
              const active = toTokens.includes(id);
              const target = popover.actorTarget(actor);
              return (
                <button
                  key={id}
                  className={classNames(
                    chipBaseClass,
                    active ? chipActiveClass : chipInactiveClass,
                  )}
                  onClick={(event) => toggle(id, event.currentTarget, active)}
                  onMouseEnter={(event) => popover.show(target, event.currentTarget)}
                  onMouseLeave={popover.scheduleHide}
                  onFocus={(event) => popover.show(target, event.currentTarget)}
                  onBlur={popover.scheduleHide}
                  disabled={actorChipDisabled}
                  aria-pressed={active}
                >
                  <span className="truncate">{label}</span>
                </button>
              );
            })}
            {sharedChat && otherButtons}
          </div>
        </div>
      </ScrollFade>

      <RecipientPopover
        anchorRef={popover.anchorRef}
        isDark={isDark}
        target={popover.visibleTarget}
        style={popover.style}
        onCancelHide={popover.cancelHide}
        onScheduleHide={popover.scheduleHide}
        onCopy={popover.copyIdentifier}
        onHide={popover.hide}
      />

      {(toTokens.length > 0 || unavailableRecipients.length > 0) && (
        <button
          className={classNames(
            "touch-target-sm flex-shrink-0 h-7 w-7 rounded-md flex items-center justify-center transition-colors opacity-50 hover:opacity-100",
            isDark
              ? "text-[var(--color-text-tertiary)] hover:bg-white/10 hover:text-[var(--color-text-primary)]"
              : "text-gray-400 hover:bg-black/5 hover:text-gray-700",
          )}
          onClick={onClearRecipients}
          disabled={busy === "send"}
          aria-label={t("clearRecipients")}
          title={t("clearRecipients")}
        >
          <CloseIcon size={12} />
        </button>
      )}
    </div>
  );
}
