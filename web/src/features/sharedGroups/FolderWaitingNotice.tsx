import { useTranslation } from "react-i18next";
import { useModalStore } from "../../stores/useModalStore";
import { Reveal } from "./Reveal";
import { useFolderWaiting } from "./useGroupDelivery";

/** 共享文件夹有事要人决定时，在群聊里说一声。 */
export function FolderWaitingNotice({ groupId }: { groupId: string }) {
  const { t } = useTranslation("layout");
  const waiting = useFolderWaiting(groupId);
  const open = useModalStore((s) => s.setGroupConnections);
  return (
    <Reveal open={waiting > 0} appear>
      <div
        role="status"
        className="chat-reading-width flex items-center gap-2 pb-2 text-xs text-[var(--color-text-secondary)]"
      >
        <span>{t("folder.waiting")}</span>
        <button type="button" className="min-h-9 underline" onClick={() => open(groupId)}>
          {t("folder.view")}
        </button>
      </div>
    </Reveal>
  );
}
