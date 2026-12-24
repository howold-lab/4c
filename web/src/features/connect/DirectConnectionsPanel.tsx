import { useDirectActions } from "./useDirectActions";
import { DirectSharedInvitations } from "./DirectSharedInvitations";
import { DirectConnectionTask } from "./DirectConnectionTask";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { DirectConnectionStart } from "./DirectConnectionStart";
import { DirectConnectionsList } from "./DirectConnectionsList";
import { DirectInvitationShare } from "./DirectPairingForms";
import { directRelationClosed } from "./directConnectionModel";

export function DirectConnectionsPanel({
  groupId,
  groupTitle = groupId,
  fill = false,
}: {
  groupId: string;
  groupTitle?: string;
  fill?: boolean;
}) {
  const { t } = useTranslation("layout");
  const actions = useDirectActions(groupId);
  const {
    error,
    submittedId,
    busy,
    status,
    pollFailed,
    task,
    start,
    invitations,
    act,
    copyInvitation,
    panel,
  } = actions;
  const ready = !!status?.listener && !!status.runtime?.listener && !pollFailed;
  const relations = status?.relations || [];
  const current = relations.filter((r) => !directRelationClosed(r));

  const isEmpty =
    !!status &&
    current.length === 0 &&
    !status.shared_invitations?.length &&
    !submittedId &&
    Object.keys(invitations).length === 0;
  const standaloneInvitations = Object.entries(invitations).filter(
    ([id]) =>
      !relations.some((r) => r.id === id) &&
      !status?.shared_invitations?.some((link) => link.id === id),
  );
  const showSplitLayout = current.length > 0;
  const listenerFooter =
    status?.listener && task !== "settings" && task !== "invite" ? (
      <div className="border-t border-[var(--glass-border-subtle)] pt-3 @[46rem]:mt-auto">
        <div className="flex items-center justify-between gap-3">
          {showSplitLayout ? (
            <div className="min-w-0 space-y-0.5 text-xs">
              <p className="flex items-center gap-2 text-[var(--color-text-secondary)]">
                <span
                  aria-hidden="true"
                  className={`h-1.5 w-1.5 shrink-0 rounded-full ${ready ? "bg-emerald-400" : "bg-[var(--color-accent-warning)]"}`}
                />
                <span className="truncate">
                  {t(ready ? "direct.listening" : "direct.listenerPending")}
                </span>
              </p>
              <p className="truncate pl-3.5 font-mono text-[var(--color-text-tertiary)]">
                {status.listener.address}
              </p>
            </div>
          ) : (
            <div className="flex min-w-0 items-center gap-2 text-xs text-[var(--color-text-secondary)]">
              <span
                aria-hidden="true"
                className={`h-1.5 w-1.5 shrink-0 rounded-full ${ready ? "bg-emerald-400" : "bg-[var(--color-accent-warning)]"}`}
              />
              <p className="min-w-0 break-all leading-relaxed">
                <span>{t(ready ? "direct.listening" : "direct.listenerPending")}</span>
                <span aria-hidden="true" className="mx-1.5 text-[var(--color-text-tertiary)]">
                  ·
                </span>
                <span className="whitespace-nowrap font-mono text-[var(--color-text-primary)]/80">
                  {status.listener.address}
                </span>
              </p>
            </div>
          )}
          <Button
            variant="ghost"
            size="sm"
            className="shrink-0 px-2 text-xs text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
            disabled={busy || pollFailed}
            onClick={() => start("settings")}
          >
            {t("direct.configure")}
          </Button>
        </div>
        {status.runtime?.error && (
          <p role="alert" className="mt-1 break-words text-xs text-[var(--color-accent-danger)]">
            {t("direct.listenerFailed")} {status.runtime.error}
          </p>
        )}
      </div>
    ) : null;
  // The same element in the same place in both layouts: a first connection that arrives while
  // someone fills in a form must not clear it.
  const primaryContent = (
    <div className={showSplitLayout ? "min-w-0 space-y-6" : "w-full min-w-0 max-w-3xl space-y-6"}>
      {task ? (
        <DirectConnectionTask groupTitle={groupTitle} actions={actions} />
      ) : (
        <DirectConnectionStart
          empty={false}
          disabled={busy || !status || pollFailed}
          onStart={start}
        />
      )}
      {/* Keep a confirmed invitation copyable even if its first status refresh fails. */}
      {standaloneInvitations.map(([id, text]) => (
        <DirectInvitationShare key={id} text={text} />
      ))}
      <DirectSharedInvitations
        divided
        invitations={status?.shared_invitations || []}
        currentAddress={pollFailed ? undefined : status?.listener?.address}
        values={invitations}
        busy={busy}
        onCopy={copyInvitation}
        onDelete={(id) => act("delete_invite", { id })}
        deleteAllowed={!!status?.capabilities?.invitation_revocation}
      />
    </div>
  );

  return (
    <div
      ref={panel}
      className={
        fill ? "@container flex min-h-full flex-col gap-4 text-sm" : "@container space-y-4 text-sm"
      }
    >
      {(error || pollFailed) && (
        <p role="alert" className="break-words text-[var(--color-accent-danger)]">
          {error || t("direct.statusUnavailable")}
        </p>
      )}
      {submittedId && !relations.some((r) => r.id === submittedId) && (
        <p role="status">{t("direct.requestSubmitted")}</p>
      )}
      {!status && !pollFailed && <p role="status">{t("direct.loading")}</p>}
      {status && !status.capabilities?.reusable_invitations && (
        <div
          role="status"
          className="space-y-1 rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)] p-3.5"
        >
          <p className="font-medium">{t("direct.reusableUnavailable")}</p>
          <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
            {t("direct.reusableUnavailableHint")}
          </p>
        </div>
      )}
      {showSplitLayout ? (
        // 已有已连接工作组时，宽屏下采用左右双栏：左侧承载操作与邀请列表，右侧常驻已连接工作组与贴底接收状态
        <div className="grid min-h-0 flex-1 gap-7 @[46rem]:grid-cols-[minmax(0,1.32fr)_minmax(17rem,0.68fr)] @[46rem]:gap-8">
          {primaryContent}
          <aside className="flex min-w-0 flex-col gap-5 border-t border-[var(--glass-border-subtle)] pt-6 @[46rem]:border-l @[46rem]:border-t-0 @[46rem]:pl-7 @[46rem]:pt-0">
            {/* Live relations stay visible in a task: approvals and uncertain outcomes surface here. */}
            <DirectConnectionsList
              relations={current}
              invitations={invitations}
              busy={busy}
              onAction={(action, id) => act(action, { id })}
            />
            {listenerFooter}
          </aside>
        </div>
      ) : task || !isEmpty ? (
        <div className="flex flex-1 flex-col justify-between gap-6">
          {primaryContent}
          {listenerFooter}
        </div>
      ) : (
        <div className="flex flex-1 flex-col justify-between gap-6">
          <div className="mx-auto my-auto flex w-full max-w-2xl flex-col pb-6">
            <DirectConnectionStart empty disabled={busy || !status || pollFailed} onStart={start} />
          </div>
          {listenerFooter}
        </div>
      )}
    </div>
  );
}
