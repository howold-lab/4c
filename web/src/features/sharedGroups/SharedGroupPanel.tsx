import { useCallback, useEffect, useRef, useState } from "react";
import { Check } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { Textarea } from "../../components/ui/textarea";
import { SelectMenu } from "../../components/ui/select-menu";
import { invalidateGroupsRead } from "../../services/api/base";
import { hasComposerDraft, useComposerStore } from "../../stores/useComposerStore";
import { useGroupStore } from "../../stores/useGroupStore";
import { copyTextToClipboard } from "../../utils/copy";
import { InviteKeyRow } from "./InviteKeyRow";
import { SharedGroupIntro } from "./SharedGroupIntro";
import { SharedMemberList } from "./SharedMemberList";
import { SharedProject } from "./SharedProject";
import {
  KEY_LIFETIMES,
  KEY_USES,
  hasSharedFolder,
  readSharedStatus,
  sharedAction,
  type SharedGroupSummary,
  type SharedKey,
} from "./sharedGroupApi";

async function refreshSharing(groupId: string) {
  invalidateGroupsRead();
  await useGroupStore.getState().refreshGroups();
  const { selectedGroupId, loadGroup } = useGroupStore.getState();
  if (selectedGroupId === groupId) await loadGroup(groupId);
}

function clearLocalSharing(groupId: string) {
  const { groupDoc, setGroupDoc } = useGroupStore.getState();
  if (groupDoc?.group_id === groupId && groupDoc.shared_group) {
    const local = { ...groupDoc };
    delete local.shared_group;
    setGroupDoc(local);
  }
  const composer = useComposerStore.getState();
  // Never silently retarget a draft that was addressed to another person.
  if (
    composer.activeGroupId === groupId &&
    !hasComposerDraft(composer) &&
    (!composer.destGroupId || composer.destGroupId === groupId) &&
    composer.toText.startsWith("user:")
  ) {
    composer.setToText("");
  }
}

/**
 * Share this Group with other people's CCCC, and hand out join keys
 * (CCCC_SHARED_GROUP_V1 §5). Plaintext stays in the open panel only.
 */
export function SharedGroupPanel({ groupId }: { groupId: string }) {
  const { t } = useTranslation("layout");
  const [summary, setSummary] = useState<SharedGroupSummary | null>(null);
  const [keys, setKeys] = useState<SharedKey[]>([]);
  const [lifetime, setLifetime] = useState<number>(86400);
  const [uses, setUses] = useState(1);
  const [keyOutput, setKeyOutput] = useState<
    | { action: "invite" | "copy_key"; id: string; text: string; copied: boolean }
    | { action: "reset_key"; id: string }
    | null
  >(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [projectActive, setProjectActive] = useState<boolean>();
  const workspaceChanged = useCallback((active?: boolean) => {
    setProjectActive(active);
    if (!active) setKeyOutput(null);
  }, []);
  const keyField = useRef<HTMLTextAreaElement>(null);
  const revision = useRef(0);
  const invalidateReads = useCallback(() => {
    revision.current++;
  }, []);

  const showLocalGroup = useCallback(() => {
    setSummary({ group_id: groupId, shared: false });
    setKeys([]);
    setProjectActive(undefined);
    setKeyOutput(null);
    setLifetime(86400);
    setUses(1);
    clearLocalSharing(groupId);
  }, [groupId]);

  const load = useCallback(async () => {
    const request = ++revision.current;
    const status = await readSharedStatus(groupId);
    if (request !== revision.current) return;
    if (!status.ok) {
      setError(status.error.message);
      return;
    }
    const current = status.result.groups?.find((group) => group.group_id === groupId);
    if (!current) return;
    if (!current.shared) {
      showLocalGroup();
      return;
    }
    setSummary(current);
    // The panel may learn about departure before the composer receives the Group update.
    if (current.read_only) {
      const { groupDoc, setGroupDoc } = useGroupStore.getState();
      const shared = groupDoc?.shared_group;
      if (groupDoc?.group_id === current.group_id && shared && !shared.read_only) {
        setGroupDoc({ ...groupDoc, shared_group: { ...shared, read_only: true } });
      }
    }
    if (current.owner && !current.read_only) {
      const listed = await sharedAction<{ keys: SharedKey[] }>("keys", { group_id: groupId });
      if (request === revision.current && listed.ok) {
        const next = listed.result.keys;
        setKeys(next);
        setKeyOutput((output) => {
          if (!output?.id) return output;
          const key = next.find((item) => item.key_id === output.id);
          return key && !key.revoked && (!key.copy_status || key.copy_status === "ready")
            ? output
            : null;
        });
      }
    } else {
      setKeyOutput(null);
      setKeys([]);
    }
  }, [groupId, showLocalGroup]);

  useEffect(() => {
    void load();
    return invalidateReads;
  }, [load, invalidateReads]);

  useEffect(() => {
    if (busy) return;
    const timer = window.setInterval(() => void load(), 5000);
    return () => window.clearInterval(timer);
  }, [busy, load]);

  const run = async (action: string, body: Record<string, unknown>) => {
    invalidateReads();
    const request = revision.current;
    const reset = action === "reset_key";
    const retrieving = action === "copy_key" || reset;
    if (retrieving || action === "invite") {
      if (!projectActive) return;
      setKeyOutput(null);
    }
    setBusy(true);
    setError("");
    try {
      const result = await sharedAction<{
        key?: string;
        key_id?: string;
        group_id?: string;
        shared?: boolean;
      }>(action, { group_id: groupId, ...body });
      if ((retrieving || action === "invite") && request !== revision.current) return;
      if (!result.ok) {
        const unsupported =
          result.error.code === "unknown_op" ||
          result.error.message === "Unknown shared Group action";
        if (retrieving) {
          // A service error may contain credential material. Never echo it.
          setError(
            t(
              unsupported
                ? "shared.updateToCopy"
                : reset
                  ? "shared.resetFailed"
                  : "shared.copyFailed",
            ),
          );
          if (!unsupported) await load();
          return;
        }
        setError(
          action === "stop_sharing" && unsupported
            ? t("shared.stopUnsupported")
            : result.error.message,
        );
        return;
      }
      if (retrieving || action === "invite") {
        const { key, key_id: id = "" } = result.result ?? {};
        if (
          typeof key !== "string" ||
          !key.trim() ||
          (retrieving &&
            (typeof id !== "string" ||
              !id.trim() ||
              (reset ? id === body.key_id : id !== body.key_id)))
        ) {
          setError(t(reset ? "shared.resetFailed" : "shared.copyFailed"));
          return;
        }
        if (reset) {
          // Rotation never writes to the clipboard or keeps the returned secret.
          setKeyOutput({ id, action: "reset_key" });
          setKeys((old) => old.filter((item) => item.key_id !== body.key_id));
          await load();
          return;
        }
        if (!hasSharedFolder(key)) {
          workspaceChanged(undefined);
          await load();
          return;
        }
        const copied = await copyTextToClipboard(key, keyField.current);
        if (request !== revision.current) return;
        setKeyOutput({ id, text: copied && action === "copy_key" ? "" : key, copied, action });
        if (action === "invite") await load();
      } else if (action === "stop_sharing") {
        // Never fall back to dissolve: older services would freeze the owner's copy too.
        if (result.result?.group_id !== groupId || result.result.shared !== false) {
          setError(t("shared.stopUnconfirmed"));
          return;
        }
        showLocalGroup();
        await refreshSharing(groupId);
      } else {
        if (action === "revoke" && keyOutput?.id === body.key_id) setKeyOutput(null);
        await load();
        if (action === "share") await refreshSharing(groupId);
      }
    } finally {
      setBusy(false);
    }
  };

  if (!summary) {
    return <p className="text-sm text-[var(--color-text-secondary)]">{t("shared.loading")}</p>;
  }

  if (!summary.shared) {
    return (
      <SharedGroupIntro busy={busy} error={error} onShare={(name) => void run("share", { name })} />
    );
  }

  const canInvite = !!summary.owner && !summary.read_only;
  const showPrimaryColumn = canInvite || (!summary.read_only && projectActive !== false);

  return (
    <div className="@container flex min-h-full flex-col gap-5 motion-safe:animate-fade-in">
      {summary.read_only && (
        <p
          role="status"
          className="rounded-lg border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)]/50 px-3.5 py-2.5 text-sm text-[var(--color-text-secondary)]"
        >
          {t(
            summary.dissolved
              ? "shared.dissolved"
              : summary.leaving
                ? "shared.leaving"
                : "shared.removed",
          )}
        </p>
      )}
      {error && (
        <p role="alert" className="text-sm text-[var(--destructive)]">
          {error}
        </p>
      )}
      <div
        className={
          showPrimaryColumn
            ? "grid flex-1 gap-7 @[46rem]:grid-cols-[minmax(0,1.25fr)_minmax(18rem,0.75fr)] @[46rem]:gap-8"
            : "flex flex-1 flex-col gap-6"
        }
      >
        {showPrimaryColumn && (
          <div className="min-w-0 space-y-7">
            {canInvite && (
              <section aria-labelledby="shared-invite" className="space-y-3.5">
                <div className="space-y-1">
                  <h3 id="shared-invite" className="text-sm font-semibold">
                    {t("shared.invite")}
                  </h3>
                  <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
                    {t(
                      projectActive === undefined
                        ? "shared.inviteSoon"
                        : projectActive
                          ? "workspace.inviteHint"
                          : "shared.folderUnavailable",
                    )}
                  </p>
                </div>
                {projectActive && (
                  <div className="flex flex-wrap items-center gap-2 rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)]/45 p-2.5">
                    <SelectMenu
                      className="max-sm:grow"
                      value={lifetime}
                      options={KEY_LIFETIMES.map((seconds) => ({
                        value: seconds,
                        label: t(`shared.lifetime.${seconds}`),
                      }))}
                      onChange={setLifetime}
                      ariaLabel={t("shared.lifetimeLabel")}
                    />
                    <SelectMenu
                      className="max-sm:grow"
                      value={uses}
                      options={KEY_USES.map((count) => ({
                        value: count,
                        label: count ? t("shared.uses", { count }) : t("shared.usesUnlimited"),
                      }))}
                      onChange={setUses}
                      ariaLabel={t("shared.usesLabel")}
                    />
                    <Button
                      size="sm"
                      className="sm:ml-auto max-sm:grow"
                      disabled={busy}
                      onClick={() =>
                        void run("invite", { expires_in_seconds: lifetime, max_uses: uses })
                      }
                    >
                      {t("shared.createKey")}
                    </Button>
                  </div>
                )}
                {keyOutput &&
                  keyOutput.action !== "reset_key" && (
                    // 新密钥可再次复制。已有密钥只在自动复制失败时显示原文。
                    <div className="space-y-2 rounded-xl border border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)] p-3 motion-safe:animate-fade-in">
                      <div className="flex items-center gap-2">
                        <span
                          role="status"
                          className="mr-auto flex items-center gap-1.5 text-xs text-[var(--color-text-secondary)]"
                        >
                          {keyOutput.copied && <Check aria-hidden="true" size={14} />}
                          {t(keyOutput.copied ? "shared.copied" : "shared.copyManual")}
                        </span>
                        {keyOutput.text && (
                          <Button
                            size="sm"
                            variant="secondary"
                            disabled={busy}
                            onClick={async () => {
                              const copied = await copyTextToClipboard(
                                keyOutput.text,
                                keyField.current,
                              );
                              setKeyOutput((current) =>
                                current === keyOutput
                                  ? {
                                      ...current,
                                      copied,
                                      text:
                                        copied && current.action !== "invite" ? "" : current.text,
                                    }
                                  : current,
                              );
                            }}
                          >
                            {t("shared.copyKey")}
                          </Button>
                        )}
                      </div>
                      {keyOutput.text && (
                        <Textarea
                          ref={keyField}
                          readOnly
                          aria-label={t("shared.copyKey")}
                          value={keyOutput.text}
                          onFocus={(event) => event.currentTarget.select()}
                          rows={2}
                          className="resize-none break-all font-mono text-xs"
                        />
                      )}
                    </div>
                  )}
                {keys.some((key) => !key.revoked && key.copy_status === "legacy") && (
                  <p className="text-xs text-[var(--color-text-secondary)]">
                    {t("shared.legacyCopyHint")}
                  </p>
                )}
                {keys.length > 0 && (
                  <ul className="divide-y divide-[var(--glass-border-subtle)]">
                    {keys.map((key) => (
                      <InviteKeyRow
                        key={key.key_id}
                        invite={key}
                        busy={busy}
                        canCopy={!!projectActive}
                        resetDone={keyOutput?.action === "reset_key" && keyOutput.id === key.key_id}
                        onCopy={() => void run("copy_key", { key_id: key.key_id })}
                        onReset={() => {
                          if (window.confirm(t("shared.resetConfirm")))
                            void run("reset_key", { key_id: key.key_id, confirm: true });
                        }}
                        onRevoke={() => void run("revoke", { key_id: key.key_id })}
                      />
                    ))}
                  </ul>
                )}
              </section>
            )}
            {!summary.read_only && (
              <SharedProject
                groupId={groupId}
                members={summary.members ?? []}
                self={summary.handle}
                owner={!!summary.owner}
                disabled={busy}
                divided={canInvite}
                onActiveChange={workspaceChanged}
                onBusyChange={setBusy}
              />
            )}
          </div>
        )}
        <aside
          className={
            showPrimaryColumn
              ? "flex min-w-0 flex-col gap-6 border-t border-[var(--glass-border-subtle)] pt-6 @[46rem]:border-l @[46rem]:border-t-0 @[46rem]:pl-7 @[46rem]:pt-0"
              : "flex min-w-0 flex-col gap-6"
          }
        >
          <SharedMemberList
            summary={summary}
            busy={busy}
            onRemove={(member) => {
              if (window.confirm(t("shared.removeConfirm", { name: member.name })))
                void run("remove_member", { handle: member.handle });
            }}
          />
          {!summary.read_only && (
            <div className="border-t border-[var(--glass-border-subtle)] pt-4 @[46rem]:mt-auto">
              <Button
                size="sm"
                variant="ghost"
                className="-ml-2 text-[var(--destructive)] hover:text-[var(--destructive)]"
                disabled={busy}
                onClick={() => {
                  const prompt = t(
                    summary.owner ? "shared.stopSharingConfirm" : "shared.leaveConfirm",
                  );
                  if (window.confirm(prompt))
                    void run(summary.owner ? "stop_sharing" : "leave", {});
                }}
              >
                {t(summary.owner ? "shared.stopSharing" : "shared.leave")}
              </Button>
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}
