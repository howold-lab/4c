import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "../ui/popover";
import { SparklesIcon } from "../Icons";
import type { Actor } from "../../types";
import { updateActor } from "../../services/api/actors";
import { formatDaemonError } from "../../utils/daemonErrorText";
import { MODEL_PICKER_MENU_ATTRIBUTE, RuntimeModelPicker } from "../modals/RuntimeModelPicker";
import { isModelRuntime, readEffort, readModel } from "../modals/runtimeModelCommand";
import {
  commandOverrideForRuntime,
  defaultCommandForRuntime,
  formatRuntimeCommand,
} from "../modals/runtimeProfileControlsModel";

/**
 * Switches a Codex, Claude Code or Antigravity member's model from its toolbar. The choice
 * is saved to the member's launch command; a running member restarts to use it.
 */
export function ActorModelSwitch({
  actor,
  groupId,
  running,
  disabled,
  compact = false,
  compactLabel,
  onRestart,
  onSaved,
}: {
  actor: Actor;
  groupId: string;
  running: boolean;
  disabled?: boolean;
  /** 多窗格紧凑控制条内使用小号高度与内边距。 */
  compact?: boolean;
  /** Shows only the icon, as the other toolbar keys do on a small screen. */
  compactLabel?: boolean;
  onRestart: () => void;
  onSaved?: () => void;
}) {
  const { t } = useTranslation("actors");
  const runtime = String(actor.runtime || "");
  const mode = actor.runtime_mode || "default";
  const saved = formatRuntimeCommand(actor.command) || defaultCommandForRuntime(runtime, mode);
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState(saved);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  if (!isModelRuntime(runtime)) return null;

  const model = readModel(saved);
  const effort = readEffort(runtime, saved);
  const label = model ? [model, effort].filter(Boolean).join(" · ") : t("runtimeModel");
  const changed = draft.trim() !== saved.trim();

  const save = async () => {
    setSaving(true);
    setError("");
    const response = await updateActor(
      groupId,
      actor.id,
      undefined,
      commandOverrideForRuntime(runtime, mode, draft),
    );
    setSaving(false);
    if (!response.ok) {
      setError(formatDaemonError(response.error));
      return;
    }
    setOpen(false);
    if (running) onRestart();
    else onSaved?.();
  };

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        if (saving) return;
        if (next) {
          setDraft(saved);
          setError("");
        }
        setOpen(next);
      }}
    >
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size={compact ? "sm" : undefined}
          disabled={disabled}
          data-lcd-key
          className={
            compact
              ? "h-7 min-h-7 max-w-40 flex-shrink-0 gap-1 rounded-lg px-2 text-xs"
              : "max-w-56 flex-shrink-0"
          }
          aria-label={t("runtimeModelSwitch", { model: label })}
          title={t("runtimeModelSwitch", { model: label })}
        >
          <SparklesIcon size={compact ? 13 : 16} />
          {compactLabel ? null : <span className="truncate">{label}</span>}
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        side="top"
        className="w-[min(26rem,calc(100vw-24px))] p-4"
        // The picker's menus render outside this popover; choosing from them is not an
        // outside click.
        onInteractOutside={(event) => {
          const target = event.target;
          if (target instanceof Element && target.closest(`[${MODEL_PICKER_MENU_ATTRIBUTE}]`)) {
            event.preventDefault();
          }
        }}
      >
        <RuntimeModelPicker
          runtime={runtime}
          command={draft}
          disabled={saving}
          onCommandChange={setDraft}
          menuClassName="z-[1310]"
        />
        {error ? (
          <p role="alert" className="mt-2 text-xs text-rose-600 dark:text-rose-400">
            {error}
          </p>
        ) : null}
        <div className="mt-3 flex justify-end gap-2">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={saving}
            onClick={() => setOpen(false)}
          >
            {t("common:cancel")}
          </Button>
          <Button type="button" size="sm" disabled={!changed || saving} onClick={() => void save()}>
            {saving
              ? t("common:loading")
              : t(running ? "runtimeModelSaveRestart" : "runtimeModelSave")}
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  );
}
