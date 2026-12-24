import { useTranslation } from "react-i18next";
import { SendIcon, StopIcon } from "../../components/Icons";
import { Button } from "../../components/ui/button";
import { LcdSpinner } from "../../components/LcdSpinner";

export function ComposerSendControl({
  onSend,
  onStopUploadWaiting,
  busy,
  canSend,
  title,
}: {
  onSend: () => void;
  onStopUploadWaiting?: () => void;
  busy: boolean;
  canSend: boolean;
  title: string;
}) {
  const { t } = useTranslation("chat");
  const sendIcon = <SendIcon data-composer-send-icon size={14} strokeWidth={1.25} />;
  const emphasizePrimary = canSend && !busy;
  return (
    <div
      data-composer-send-control
      className={`ml-auto flex shrink-0 items-stretch rounded-xl transition-colors ${
        emphasizePrimary ? "" : "bg-[var(--glass-tab-bg)]"
      }`}
    >
      {onStopUploadWaiting && (
        <Button
          variant="ghost"
          className="h-[44px] min-h-[44px] w-[44px] px-0 @min-[600px]/composer:h-8 @min-[600px]/composer:min-h-8 @min-[600px]/composer:w-8"
          onClick={onStopUploadWaiting}
          aria-label={t("stopUploadWaiting")}
          title={t("stopUploadWaiting")}
        >
          <StopIcon size={14} strokeWidth={1.25} />
        </Button>
      )}
      <Button
        variant={emphasizePrimary ? "default" : "ghost"}
        data-composer-send-primary
        data-busy={busy ? "" : undefined}
        className={`h-[44px] min-h-[44px] min-w-[44px] rounded-xl px-3 text-xs shadow-none @min-[600px]/composer:h-8 @min-[600px]/composer:min-h-8 @min-[600px]/composer:min-w-9 @min-[600px]/composer:px-3 ${
          emphasizePrimary
            ? "hover:brightness-100 hover:bg-[color-mix(in_srgb,var(--primary)_86%,var(--primary-foreground))] active:bg-[color-mix(in_srgb,var(--primary)_94%,var(--primary-foreground))] dark:hover:bg-[color-mix(in_srgb,var(--primary)_55%,white)] dark:active:bg-[color-mix(in_srgb,var(--primary)_90%,black)]"
            : ""
        }`}
        onClick={onSend}
        disabled={busy || !canSend}
        aria-label={busy ? t("sending") : t("sendMessage")}
        title={busy ? t("sending") : title}
      >
        {busy ? <LcdSpinner className="h-4 w-4">{sendIcon}</LcdSpinner> : sendIcon}
        <span
          data-composer-send-label
          className="hidden max-w-28 truncate @min-[600px]/composer:inline"
        >
          {t("modeSend")}
        </span>
      </Button>
    </div>
  );
}
