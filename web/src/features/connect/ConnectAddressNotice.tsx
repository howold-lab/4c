import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { accountManagementUrl } from "../../components/modals/settings/reachMembershipModel";

export function ConnectAddressNotice({
  name,
  accountOrigin,
  failed,
  onCheck,
}: {
  name: string;
  accountOrigin?: string | null;
  failed: boolean;
  onCheck: () => Promise<void>;
}) {
  const { t, i18n } = useTranslation(["layout", "settings"]);
  const devicesUrl = accountManagementUrl(accountOrigin, i18n.resolvedLanguage || i18n.language);
  const [check, setCheck] = useState<"idle" | "checking" | "checked">("idle");
  return (
    <section className="flex flex-1 items-center justify-center overflow-y-auto p-6 text-center">
      <div className="w-full max-w-md space-y-3">
        <h2 className="text-base font-semibold text-[var(--color-text-primary)]">
          {t("connect.noRemoteAccess")}
        </h2>
        <p className="break-words text-sm leading-relaxed text-[var(--color-text-secondary)]">
          {t("connect.addressSetupHint", { name })}
        </p>
        <p className="text-sm font-medium text-[var(--color-text-primary)]">
          {[t("settings"), t("settings:navigation.global"), t("settings:tabs.webAccess")].join(
            " → ",
          )}
        </p>
        <ul className="mx-auto w-fit list-disc space-y-1 ps-5 text-start text-sm leading-relaxed text-[var(--color-text-secondary)]">
          <li>{t("connect.managedAddressHint", { route: t("settings:webAccess.reach.title") })}</li>
          <li>
            {t("connect.customAddressHint", {
              route: [
                t("settings:webAccess.goals.public.title"),
                t("settings:webAccess.webPublicUrlLabel"),
              ].join(" → "),
            })}
          </li>
        </ul>
        <Button
          variant="secondary"
          disabled={check === "checking"}
          onClick={async () => {
            setCheck("checking");
            await onCheck();
            setCheck("checked");
          }}
        >
          {t(check === "checking" ? "connect.checkingAddress" : "connect.checkAddress")}
        </Button>
        <p role="status" className="text-xs text-[var(--color-text-secondary)]">
          {t(
            failed
              ? "connect.refreshFailed"
              : check === "checked"
                ? "connect.addressStillMissing"
                : "connect.addressAutoOpen",
          )}
        </p>
        {devicesUrl ? (
          <p className="border-t border-[var(--glass-border-subtle)] pt-3 text-xs leading-relaxed text-[var(--color-text-secondary)]">
            {t("connect.removeDeviceHint")}{" "}
            <a
              href={devicesUrl}
              target="_blank"
              rel="noopener noreferrer"
              className="font-medium text-[var(--color-text-primary)] underline underline-offset-2"
            >
              {t("connect.openAccountDevices")}
            </a>
          </p>
        ) : null}
      </div>
    </section>
  );
}
