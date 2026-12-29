import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { UnderlineTabs } from "../../components/ui/underline-tabs";
import { classNames } from "../../utils/classNames";
import { Cable, Globe2, Users } from "lucide-react";
import { LcdIcon } from "../../components/Icons";
import { DirectConnectionsPanel } from "./DirectConnectionsPanel";
import { AccountGroupConnectionsPanel } from "./AccountGroupConnectionsPanel";
import { SharedGroupPanel } from "../sharedGroups/SharedGroupPanel";

type Purpose = "shared" | "other";
type OtherChannel = "account" | "direct";

export function GroupConnectionsPanel(props: {
  groupId: string;
  groupTitle?: string;
  invitation?: string;
  fill?: boolean;
  onOpenAccount: () => void;
}) {
  const { t } = useTranslation("layout");
  const modeId = useId();
  // 默认以「邀请入群」为主；带跨组邀请深链进入时锁定到「联系另一个组 → 通过会员账户」。
  const [purpose, setPurpose] = useState<Purpose>("shared");
  const [otherChannel, setOtherChannel] = useState<OtherChannel>("account");
  const activePurpose: Purpose = props.invitation ? "other" : purpose;
  const activeChannel: OtherChannel = props.invitation ? "account" : otherChannel;
  return (
    <div className={props.fill ? "flex h-full min-h-0 flex-col" : "space-y-4"}>
      {!props.invitation && (
        <div className="shrink-0">
          <UnderlineTabs
            ariaLabel={t("groupConnections.title")}
            idBase={modeId}
            // 仅挂载当前目的面板，避免后台轮询另一路状态。
            tabs={(["shared", "other"] as const).map((option) => ({
              id: option,
              panelId: `${modeId}-panel`,
              label: (
                <span
                  className={classNames(
                    "inline-flex items-center gap-1.5 text-[13px] transition-opacity sm:gap-2 sm:text-sm",
                    option === "other" &&
                      activePurpose !== "other" &&
                      "text-xs opacity-70 hover:opacity-100 sm:text-[13px]",
                  )}
                >
                  <LcdIcon
                    icon={option === "shared" ? Users : Cable}
                    glyph={option === "shared" ? "user" : "link"}
                    aria-hidden="true"
                    className="h-3.5 w-3.5 shrink-0 sm:h-4 sm:w-4"
                  />
                  {t(option === "shared" ? "shared.tab" : "groupConnections.otherGroupTab")}
                </span>
              ),
            }))}
            activeId={activePurpose}
            onChange={(option) => setPurpose(option as Purpose)}
          />
        </div>
      )}
      <div
        key={activePurpose}
        role={props.invitation ? "region" : "tabpanel"}
        id={`${modeId}-panel`}
        aria-labelledby={props.invitation ? undefined : `${modeId}-tab-${activePurpose}`}
        aria-label={props.invitation ? t("direct.account") : undefined}
        className={classNames(
          "motion-safe:animate-fade-in motion-reduce:animate-none",
          props.fill
            ? "flex min-h-0 flex-1 flex-col overflow-y-auto pt-5 pb-3.5 sm:pt-6 sm:pb-4"
            : "",
        )}
      >
        {activePurpose === "shared" ? (
          <SharedGroupPanel key={props.groupId} groupId={props.groupId} />
        ) : (
          <div className={props.fill ? "flex min-h-full flex-col gap-6" : "space-y-4"}>
            {!props.invitation && (
              <div className="flex flex-wrap items-center justify-between gap-3">
                {/* 联系另一个组：保持会员在先，直接连接次之；保留在切换区外以维持按钮焦点。 */}
                <div
                  role="group"
                  aria-label={t("groupConnections.otherGroupTab")}
                  className="inline-flex flex-wrap gap-1 rounded-lg bg-[var(--glass-tab-bg)] p-1"
                >
                  {(["account", "direct"] as const).map((channel) => {
                    const selected = activeChannel === channel;
                    return (
                      <button
                        key={channel}
                        type="button"
                        aria-pressed={selected}
                        onClick={() => setOtherChannel(channel)}
                        className={classNames(
                          "inline-flex min-h-8 items-center gap-1.5 rounded-md px-3 py-1 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--color-accent-primary)]",
                          selected
                            ? "bg-[var(--color-bg-primary)] text-[var(--color-text-primary)] shadow-xs"
                            : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]",
                        )}
                      >
                        <LcdIcon
                          icon={channel === "account" ? Globe2 : Cable}
                          glyph={channel === "account" ? "globe" : "link"}
                          aria-hidden="true"
                          className="h-3.5 w-3.5 shrink-0"
                        />
                        <span>{t(channel === "account" ? "direct.account" : "direct.title")}</span>
                        <span className="text-[11px] font-normal text-[var(--color-text-muted)]">
                          ·{" "}
                          {t(
                            channel === "account"
                              ? "groupConnections.accountRequirement"
                              : "groupConnections.directRequirement",
                          )}
                        </span>
                      </button>
                    );
                  })}
                </div>
                <p className="text-xs text-[var(--color-text-tertiary)]">
                  {t("groupConnections.otherGroupHint")}
                </p>
              </div>
            )}
            <div
              key={activeChannel}
              className="flex min-h-0 flex-1 flex-col motion-safe:animate-fade-in motion-reduce:animate-none"
            >
              {activeChannel === "direct" ? (
                <DirectConnectionsPanel
                  fill={props.fill}
                  key={props.groupId}
                  groupId={props.groupId}
                  groupTitle={props.groupTitle}
                />
              ) : (
                <AccountGroupConnectionsPanel key={props.groupId} {...props} />
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
