import { useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { LocalSessionsIcon } from "../../components/Icons";
import { IconButton } from "../../components/ui/icon-button";
import { ModalFrame } from "../../components/modals/ModalFrame";
import { LocalSessionsPicker } from "./LocalSessionsPicker";

/**
 * The sidebar's "Connect sessions" key. Upstream moved joining native sessions into
 * Add Agent and New Group; this fork keeps the key beside the Group list and opens the
 * same picker in a dialog, aimed at the selected Group.
 */
export function LocalSessionsButton({
  collapsed,
  isDark,
  initialTargetGroupId,
  onSelectGroup,
}: {
  collapsed: boolean;
  isDark: boolean;
  initialTargetGroupId?: string;
  onSelectGroup: (id: string) => void;
}) {
  const { t } = useTranslation("layout");
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const close = () => {
    setOpen(false);
    setBusy(false);
  };
  return (
    <>
      {collapsed ? (
        <IconButton
          type="button"
          size="touch"
          onClick={() => setOpen(true)}
          label={t("localSessions.connect")}
        >
          <LocalSessionsIcon size={18} />
        </IconButton>
      ) : (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="h-[44px] min-h-[44px] shrink-0 gap-1 px-2 py-0 text-[0.8125rem] md:h-8 md:min-h-8"
          onClick={() => setOpen(true)}
          title={t("localSessions.connect")}
        >
          <LocalSessionsIcon size={14} aria-hidden="true" />
          {t("localSessions.connectShort")}
        </Button>
      )}
      {open &&
        createPortal(
          <ModalFrame
            isDark={isDark}
            onClose={close}
            title={t("localSessions.connect")}
            titleId="local-sessions-dialog-title"
            closeAriaLabel={t("common:close")}
            closeDisabled={busy}
            panelClassName="w-full max-w-3xl"
          >
            <LocalSessionsPicker
              active
              groupId={initialTargetGroupId ?? null}
              isDark={isDark}
              onClose={close}
              onSelectGroup={(id) => {
                onSelectGroup(id);
                close();
              }}
              onBusyChange={setBusy}
            />
          </ModalFrame>,
          document.body,
        )}
    </>
  );
}
