import { useTranslation } from "react-i18next";
import { ChevronLeft } from "lucide-react";
import { LcdIcon } from "../../components/Icons";
import { Button } from "../../components/ui/button";
import { DirectJoinForm, DirectReceiveForm } from "./DirectPairingForms";
import { readDirectInvitation, directInvitationExpired } from "./directConnectionModel";
import type { useDirectActions } from "./useDirectActions";

export function DirectConnectionTask({
  groupTitle,
  actions,
}: {
  groupTitle: string;
  actions: ReturnType<typeof useDirectActions>;
}) {
  const { t } = useTranslation("layout");
  const { task, taskHeading, busy, status, incoming, setIncoming, closeTask, setError, act } =
    actions;
  if (!task) return null;
  const reusable = !!status?.capabilities?.reusable_invitations;
  return (
    <section className="space-y-4">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <Button
          size="sm"
          variant="ghost"
          className="-ml-2 h-8 min-h-8 shrink-0 gap-1 px-2 text-xs text-[var(--color-text-secondary)] [@media(pointer:coarse)]:min-h-10"
          disabled={busy}
          onClick={closeTask}
        >
          <LcdIcon
            icon={ChevronLeft}
            glyph="chevron-left"
            className="h-3.5 w-3.5"
            aria-hidden="true"
          />
          {t("direct.back")}
        </Button>
        <h3 ref={taskHeading} tabIndex={-1} className="text-sm font-semibold outline-none">
          {t(
            task === "invite"
              ? "direct.inviteGroup"
              : task === "join"
                ? "direct.useInvite"
                : "direct.configure",
          )}
        </h3>
      </div>
      {task === "join" ? (
        <DirectJoinForm
          groupTitle={groupTitle}
          incoming={incoming}
          setIncoming={setIncoming}
          busy={busy}
          onJoin={() => {
            const preview = readDirectInvitation(incoming);
            if (!preview || directInvitationExpired(preview.expires_at)) {
              setError(t("direct.expiredHint"));
              return;
            }
            if (preview.permanent && !status?.capabilities?.permanent_invitations) {
              setError(t("direct.permanentUpgrade"));
              return;
            }
            if (preview.reusable && !reusable) {
              setError(t("direct.reusableUpgrade"));
              return;
            }
            void act("join", { invitation: incoming.trim() });
          }}
        />
      ) : (
        <>
          <DirectReceiveForm
            key={task}
            listener={status?.listener || null}
            addresses={status?.addresses || []}
            inviteMode={task === "invite"}
            addressesCurrent={!!status && !actions.pollFailed}
            name={status?.display_name || ""}
            busy={busy}
            reusableSupported={reusable}
            permanentSupported={reusable && !!status?.capabilities?.permanent_invitations}
            onSave={(listener, name, previous, permanent) =>
              void act(task === "invite" ? "invite" : "configure", {
                listener,
                display_name: name,
                expected_listener: previous,
                ...(task === "invite" ? { permanent } : {}),
              })
            }
            onStop={() =>
              void act("configure", { listener: null, expected_listener: status?.listener })
            }
          />
          {busy && (
            <p role="status">{t(task === "invite" ? "direct.preparing" : "direct.saving")}</p>
          )}
          {status?.runtime?.error && (
            <p className="break-words text-[var(--color-accent-danger)]" role="alert">
              {t("direct.listenerFailed")} {status.runtime.error}
            </p>
          )}
        </>
      )}
    </section>
  );
}
