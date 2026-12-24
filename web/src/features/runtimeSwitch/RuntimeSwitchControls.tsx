import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { AcpRuntimeMode } from "../../components/modals/AcpRuntimeMode";
import { ActorWorkingDirectory } from "../../components/modals/ActorWorkingDirectory";
import { RuntimeSelector } from "../../components/modals/RuntimeSelector";
import { OpenCodeManagedModelHint } from "../../components/modals/RuntimeProfileControls";
import {
  commandOverrideForRuntime,
  runtimeCommandHint,
} from "../../components/modals/runtimeProfileControlsModel";
import {
  RuntimeProfilePicker,
  RuntimeConfigurationModePicker,
} from "../../components/modals/RuntimeProfileControls";
import { SelectCombobox } from "../../components/SelectCombobox";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import * as api from "../../services/api";
import { isDeviceSessionSource } from "../localSessions/remoteSessionPolicy";
import type { ApiResponse } from "../../services/api/base";
import { fetchLocalSessions } from "../../services/api/localSessions";
import { fetchDeviceSessionSources } from "../../services/api/sessionNodes";
import { useGroupStore } from "../../stores";
import {
  isWebModelRuntime,
  supportsAcpMode,
  SUPPORTED_RUNTIMES,
  type Actor,
  type ActorProfile,
  type DeviceSessionSource,
  type GroupDoc,
  type LocalSessionSource,
  type RuntimeInfo,
  type RuntimeMode,
  type SupportedRuntime,
} from "../../types";
import { actorGenerationIdentity } from "../../utils/actorIdentity";
import { actorProfileIdentityKey } from "../../utils/actorProfiles";
import { runtimeDetectionKey } from "../../utils/runtimeDetection";
import { commandChangesWithMode, initialRuntimeMode } from "../../utils/runtimeModes";
import { secretsDeletedBySwitch } from "./switchedAwaySecrets";
import { runtimeSwitchErrorMessage, runtimeSwitchStartError } from "./runtimeSwitchOutcome";
import { refreshRuntimeSwitchGroup } from "./runtimeSwitchState";

const MANAGED_RUNTIMES = SUPPORTED_RUNTIMES.filter((runtime) => !isWebModelRuntime(runtime));
const WEB_RUNTIMES = SUPPORTED_RUNTIMES.filter((runtime) => isWebModelRuntime(runtime));

export function RuntimeSwitchControls({
  groupId,
  actor,
  targetKind,
  dirty,
  disabled,
  runtimes,
  profiles,
  profilesBusy,
  onRequestProfiles,
  onOutcomeUnknown,
  onSwitched,
  onWebSetupReady,
  onCurrentSourceDirectory,
  scopes = [],
  activeScopeKey,
}: {
  groupId: string;
  actor: Actor;
  targetKind: "native" | "managed" | "web";
  dirty: boolean;
  disabled: boolean;
  runtimes: RuntimeInfo[];
  profiles: ActorProfile[];
  profilesBusy: boolean;
  onRequestProfiles?: () => Promise<void> | void;
  onOutcomeUnknown?: () => void;
  onSwitched?: () => void;
  onWebSetupReady?: (runtime: string) => void;
  onCurrentSourceDirectory?: (directory: string) => void;
  scopes?: NonNullable<GroupDoc["scopes"]>;
  activeScopeKey?: string;
}) {
  const { t } = useTranslation("actors");
  const [localSources, setLocalSources] = useState<LocalSessionSource[]>([]);
  const [deviceSources, setDeviceSources] = useState<DeviceSessionSource[]>([]);
  const [members, setMembers] = useState<Actor[] | null>(null);
  const [sourceId, setSourceId] = useState(actor.external_session_id || "");
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState(false);
  const [refreshKey, setRefreshKey] = useState(0);
  const [runtime, setRuntime] = useState<SupportedRuntime>(
    targetKind === "web" ? "web_model" : "codex",
  );
  const [runtimeMode, setRuntimeMode] = useState<RuntimeMode>("default");
  const [command, setCommand] = useState("");
  const [defaultScopeKey, setDefaultScopeKey] = useState(actor.default_scope_key || "");
  const [directoryBusy, setDirectoryBusy] = useState(false);
  const [configMode, setConfigMode] = useState<"custom" | "profile">("custom");
  const [profileKey, setProfileKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [blocked, setBlocked] = useState(false);
  // The switch waiting for a yes, with the secrets it deletes (undefined: could not be read).
  const [asking, setAsking] = useState<{ target: string; keys?: string[] } | null>(null);
  const [result, setResult] = useState<api.ActorRuntimeSwitchResult | null>(null);
  const runtimeDetectionStatus = useGroupStore((state) => state.runtimeDetectionStatus);

  useEffect(() => {
    if (targetKind !== "native") return;
    let active = true;
    setLoading(true);
    setLoadError(false);
    setLocalSources([]);
    setDeviceSources([]);
    setMembers(null);
    const load = <T,>(request: Promise<ApiResponse<T>>, accept: (result: T) => void) =>
      request
        .then((response) => {
          if (!active) return;
          if (response.ok) accept(response.result);
          else setLoadError(true);
        })
        .catch(() => {
          if (active) setLoadError(true);
        });
    void Promise.all([
      load(fetchLocalSessions(), ({ sources }) => {
        const local = sources.filter((source) => !isDeviceSessionSource(source));
        setLocalSources(local);
        onCurrentSourceDirectory?.(
          local.find((source) => source.source_id === actor.external_session_id)?.cwd || "",
        );
      }),
      load(fetchDeviceSessionSources(), ({ sources }) => setDeviceSources(sources)),
      load(api.fetchActors(groupId, false, { noCache: true }), ({ actors }) => setMembers(actors)),
    ]).then(() => {
      if (active) setLoading(false);
    });
    return () => {
      active = false;
    };
  }, [
    actor.external_session_id,
    actor.id,
    groupId,
    onCurrentSourceDirectory,
    refreshKey,
    targetKind,
  ]);

  const choices = [...localSources, ...deviceSources].map((source) => {
    const owner = members?.find(
      (member) => member.id !== actor.id && member.external_session_id === source.source_id,
    );
    const device = isDeviceSessionSource(source);
    const sessionTarget = device
      ? source.source_revision && {
          kind: "device" as const,
          source_id: source.source_id,
          expected_source_revision: source.source_revision,
        }
      : source.native_session_id && {
          kind: "native" as const,
          source_id: source.source_id,
          expected_native_session_id: source.native_session_id,
        };
    const ownerName =
      owner?.title && owner.title !== owner.id ? `${owner.title} (${owner.id})` : owner?.id;
    return {
      value: source.source_id,
      label: [
        device ? source.node_name || source.node_id : "",
        source.runtime,
        source.title || (device ? source.source_id : source.native_session_id),
      ]
        .filter(Boolean)
        .join(" · "),
      description: [
        source.cwd,
        owner ? t("runtimeSwitch.sourceInUse", { name: ownerName }) : "",
        !source.connected ? t("runtimeSwitch.sourceOffline") : "",
      ]
        .filter(Boolean)
        .join(" · "),
      disabled: Boolean(owner || !source.connected || !sessionTarget),
      directory: source.cwd,
      target:
        members && !owner && source.connected && source.source_id !== actor.external_session_id
          ? sessionTarget || undefined
          : undefined,
    };
  });
  const selectedSource = choices.find((source) => source.value === sourceId);
  const availableProfiles = profiles.filter(
    (profile) => isWebModelRuntime(profile.runtime) === (targetKind === "web"),
  );
  const selectedProfile = availableProfiles.find(
    (profile) => actorProfileIdentityKey(profile) === profileKey,
  );
  const nativeAccessPaused = Boolean(actor.external_session_id) && actor.enabled === false;
  const generation = actorGenerationIdentity(actor);
  const expectedUpdatedAt = actor.updated_at;
  const runtimeInfo = runtimes.find((item) => item.name === runtime);
  const commandHint = runtimeCommandHint(runtime, runtimeMode, runtimeInfo?.recommended_command);
  const savedCommand = commandOverrideForRuntime(
    runtime,
    runtimeMode,
    command.trim() || commandHint,
  );
  const detection = runtimeDetectionKey(runtime, runtimeInfo, runtimeDetectionStatus, runtimeMode);
  // A checked runtime may use its recommended command; an explicit command
  // remains usable when automatic detection cannot establish availability.
  const runtimeReady = targetKind === "web" || detection === "detected" || Boolean(command.trim());
  const scopeUnavailable =
    targetKind === "managed" &&
    Boolean(defaultScopeKey && !scopes.some((scope) => scope.scope_key === defaultScopeKey));
  const target =
    targetKind === "native"
      ? selectedSource?.target
      : configMode === "profile"
        ? selectedProfile && Number.isInteger(selectedProfile.revision)
          ? {
              kind: "managed" as const,
              patch: {
                runtime: String(selectedProfile.runtime),
                ...(targetKind === "managed" && defaultScopeKey !== (actor.default_scope_key || "")
                  ? { default_scope_key: defaultScopeKey }
                  : {}),
              },
              profile_id: selectedProfile.id,
              profile_scope: selectedProfile.scope || "global",
              profile_owner: selectedProfile.owner_id || undefined,
              expected_profile_revision: selectedProfile.revision,
              start: !nativeAccessPaused,
            }
          : undefined
        : runtime && runtimeReady
          ? {
              kind: "managed" as const,
              patch: {
                runtime,
                ...(targetKind === "managed"
                  ? {
                      runtime_mode: supportsAcpMode(runtime)
                        ? runtimeMode
                        : ("default" as RuntimeMode),
                      command: savedCommand,
                    }
                  : {}),
                ...(targetKind === "managed" && defaultScopeKey !== (actor.default_scope_key || "")
                  ? { default_scope_key: defaultScopeKey }
                  : {}),
              },
              start: !nativeAccessPaused,
            }
          : undefined;

  const request: api.ActorRuntimeSwitchRequest | undefined =
    target && generation !== undefined && expectedUpdatedAt !== undefined
      ? {
          expected_actor_generation: generation,
          expected_actor_updated_at: expectedUpdatedAt,
          ...(actor.external_session_id ? { expected_source_id: actor.external_session_id } : {}),
          target,
        }
      : undefined;
  const requestKey = JSON.stringify(request);
  const confirming = !busy && asking?.target === requestKey ? asking : null;
  const submit = async (confirmed = false) => {
    const args = request;
    if (!args || busy || blocked) return;
    setBusy(true);
    setError("");
    if (!confirmed) {
      const keys = await secretsDeletedBySwitch(groupId, actor, args.target);
      if (!keys || keys.length) {
        setAsking({ target: requestKey, keys });
        setBusy(false);
        return;
      }
    }
    setAsking(null);
    let setupRuntime = "";
    try {
      const response = await api.switchActorRuntime(groupId, actor.id, args);
      if (!response.ok) {
        const code = response.error.code;
        const unknown = code === "actor_switch_unknown";
        if (unknown || code === "actor_switch_conflict") {
          setBlocked(true);
          onOutcomeUnknown?.();
        }
        const details = response.error.details;
        const cause =
          details && typeof details === "object" && "cause" in details ? details.cause : null;
        const reselect =
          args.target.kind === "device" &&
          [code, cause].some(
            (value) =>
              value === "local_session_source_changed" || value === "local_session_offline",
          );
        if (reselect) {
          setSourceId("");
          setDeviceSources([]);
        }
        const error = reselect
          ? { ...response.error, message: t("runtimeSwitch.reselectDeviceSource") }
          : response.error;
        setError(runtimeSwitchErrorMessage(error, (key) => t(key)));
      } else {
        setResult(response.result);
        onSwitched?.();
        if (
          response.result.completion === "done" &&
          isWebModelRuntime(response.result.to.runtime) &&
          response.result.from.runtime !== response.result.to.runtime
        )
          setupRuntime = response.result.to.runtime;
      }
    } catch {
      setBlocked(true);
      onOutcomeUnknown?.();
      setError(t("runtimeSwitch.unknown"));
    } finally {
      try {
        await refreshRuntimeSwitchGroup(groupId);
        if (setupRuntime) onWebSetupReady?.(setupRuntime);
      } catch {
        setMessage(t("runtimeSwitch.refreshFailed"));
      }
      setBusy(false);
    }
  };

  return (
    <div className="space-y-4">
      {targetKind === "native" ? (
        <div className="space-y-2">
          <label className="block text-xs font-medium text-[var(--color-text-muted)]">
            {t("runtimeSwitch.source")}
          </label>
          <SelectCombobox
            value={sourceId}
            onChange={setSourceId}
            ariaLabel={t("runtimeSwitch.source")}
            placeholder={t("runtimeSwitch.chooseSource")}
            emptyText={t("runtimeSwitch.sourceEmpty")}
            searchable
            disabled={disabled || busy || !members || blocked || Boolean(result)}
            items={choices}
            className="w-full min-h-11 rounded-xl border px-4 py-2.5 text-sm pointer-fine:min-h-9 pointer-fine:py-1.5 glass-input text-[var(--color-text-primary)]"
            contentClassName="[&_[role=option]_.truncate]:whitespace-normal"
          />
          <p className="text-xs text-[var(--color-text-muted)]">{t("runtimeSwitch.sourceHint")}</p>
          {loadError ? (
            <p role="alert" className="text-xs text-rose-600 dark:text-rose-400">
              {t("runtimeSwitch.sourceLoadFailed")}
            </p>
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={loading || busy || disabled}
            onClick={() => setRefreshKey((value) => value + 1)}
          >
            {t("runtimeSwitch.refreshSources")}
          </Button>
        </div>
      ) : (
        <div className="space-y-4">
          <RuntimeConfigurationModePicker
            value={configMode}
            disabled={disabled || busy || Boolean(result)}
            onChange={(mode) => {
              setConfigMode(mode);
              if (mode === "profile") void onRequestProfiles?.();
            }}
          />
          {configMode === "profile" ? (
            <RuntimeProfilePicker
              value={profileKey}
              profiles={availableProfiles}
              busy={profilesBusy}
              disabled={disabled || busy || Boolean(result)}
              onChange={setProfileKey}
            />
          ) : (
            <div className="space-y-3">
              <RuntimeSelector
                value={runtime}
                runtimeMode={runtimeMode}
                disabled={disabled || busy || Boolean(result)}
                allowedRuntimes={targetKind === "web" ? WEB_RUNTIMES : MANAGED_RUNTIMES}
                onChange={(value) => {
                  const next = value as SupportedRuntime;
                  const nextMode = initialRuntimeMode(next);
                  setRuntime(next);
                  setRuntimeMode(nextMode);
                  setCommand(
                    runtimeCommandHint(
                      next,
                      nextMode,
                      runtimes.find((item) => item.name === next)?.recommended_command,
                    ),
                  );
                }}
                ariaLabel={t("runtimeSwitch.targetRuntime")}
              />
              {targetKind === "managed" && supportsAcpMode(runtime) ? (
                <AcpRuntimeMode
                  runtime={runtime}
                  value={runtimeMode}
                  onChange={(mode) => {
                    setRuntimeMode(mode);
                    if (commandChangesWithMode(runtime) && command.trim() === commandHint) {
                      setCommand(runtimeCommandHint(runtime, mode));
                    }
                  }}
                  disabled={disabled || busy}
                />
              ) : null}
              {targetKind === "managed" ? (
                <label className="block space-y-2 text-xs font-medium text-[var(--color-text-muted)]">
                  <span>{t("runtimeSwitch.command")}</span>
                  <Input
                    value={command}
                    onChange={(event) => setCommand(event.target.value)}
                    placeholder={commandHint}
                    disabled={disabled || busy || Boolean(result)}
                  />
                  {runtime === "kilo" ? <OpenCodeManagedModelHint runtime={runtime} /> : null}
                </label>
              ) : null}
            </div>
          )}
          {targetKind === "managed" ? (
            <ActorWorkingDirectory
              groupId={groupId}
              scopes={scopes}
              activeScopeKey={activeScopeKey}
              value={defaultScopeKey}
              onChange={setDefaultScopeKey}
              onBusyChange={setDirectoryBusy}
              disabled={disabled || busy || Boolean(result)}
              hint={t("workingDirectoryEditHint")}
            />
          ) : null}
        </div>
      )}
      {generation === undefined || expectedUpdatedAt === undefined ? (
        <p role="alert" className="text-xs text-rose-600 dark:text-rose-400">
          {t("runtimeSwitch.identityMissing")}
        </p>
      ) : null}
      {message ? (
        <p role="status" className="text-xs text-[var(--color-text-secondary)]">
          {message}
        </p>
      ) : null}
      {error ? (
        <p role="alert" className="text-xs text-rose-600 dark:text-rose-400">
          {error}
        </p>
      ) : null}
      {result ? (
        <div role="status" className="space-y-1 text-xs text-[var(--color-text-secondary)]">
          <p>{t("runtimeSwitch.completed")}</p>
          {result.completion === "pending" ? <p>{t("runtimeSwitch.pending")}</p> : null}
          {result.start === "error" ? (
            <p>{runtimeSwitchStartError(result.start_error, (key) => t(key))}</p>
          ) : null}
          {result.start === "pending" ? <p>{t("runtimeSwitch.startPending")}</p> : null}
          {result.start === "stopped" ? <p>{t("runtimeSwitch.stopped")}</p> : null}
          {result.access_paused ? <p>{t("runtimeSwitch.accessPaused")}</p> : null}
          {result.completion === "done" &&
          isWebModelRuntime(result.to.runtime) &&
          result.from.runtime !== result.to.runtime ? (
            <p>{t("runtimeSwitch.webConnectionRequired")}</p>
          ) : null}
        </div>
      ) : confirming ? (
        <div role="alert" className="space-y-3">
          <p className="break-words text-xs text-[var(--color-text-primary)]">
            {confirming.keys
              ? t("runtimeSwitch.deletesSecrets", { keys: confirming.keys.join(", ") })
              : t("runtimeSwitch.mayDeleteSecrets")}
          </p>
          <div className="flex flex-wrap gap-2">
            <Button
              type="button"
              variant="destructive"
              disabled={disabled || dirty || directoryBusy || scopeUnavailable || blocked}
              onClick={() => void submit(true)}
            >
              {t("runtimeSwitch.deleteAndSwitch")}
            </Button>
            <Button type="button" variant="outline" onClick={() => setAsking(null)}>
              {t("common:cancel")}
            </Button>
          </div>
        </div>
      ) : (
        <Button
          type="button"
          disabled={disabled || busy || directoryBusy || scopeUnavailable || blocked || !request}
          onClick={() => {
            setError("");
            setMessage("");
            if (dirty) {
              setError(t("runtimeSwitch.dirty"));
              return;
            }
            void submit();
          }}
        >
          {t(busy ? "runtimeSwitch.switching" : "runtimeSwitch.switch")}
        </Button>
      )}
    </div>
  );
}
