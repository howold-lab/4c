import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import { SelectMenu } from "../ui/select-menu";
import {
  fetchRuntimeModels,
  type ListedModelRuntime,
  type RuntimeModel,
} from "../../services/api/system";
import { RUNTIME_INFO } from "../../types";
import { defaultCommandForRuntime } from "./runtimeProfileControlsModel";
import {
  hasSeparateEffort,
  modelFlag,
  readEffort,
  readModel,
  withModelSelection,
  type ModelRuntime,
} from "./runtimeModelCommand";

const DEFAULT = "__runtime_default__";

/** Marks the picker's menus, so a surrounding popover can tell them from an outside click. */
export const MODEL_PICKER_MENU_ATTRIBUTE = "data-runtime-model-menu";

const CLAUDE_EFFORTS = ["low", "medium", "high", "xhigh", "max"].map((value) => ({ value }));

/**
 * Claude Code has no listing command. Its aliases follow the newest model of each
 * family, so this list does not go stale when a model is released.
 */
const CLAUDE_MODELS: RuntimeModel[] = [
  { id: "fable", label: "Fable", is_default: false, efforts: CLAUDE_EFFORTS },
  { id: "opus", label: "Opus", is_default: false, efforts: CLAUDE_EFFORTS },
  { id: "sonnet", label: "Sonnet", is_default: false, efforts: CLAUDE_EFFORTS },
  { id: "haiku", label: "Haiku", is_default: false, efforts: [] },
];

type Listing =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "ready"; models: RuntimeModel[] }
  | { status: "failed"; notInstalled: boolean };

/**
 * Model and reasoning effort for a Codex, Claude Code or Antigravity member. Codex and
 * Antigravity are listed from the installed CLI, so a newly released model appears
 * without a CCCC update. The choice is written to the launch command.
 */
export function RuntimeModelPicker({
  runtime,
  command,
  disabled,
  onCommandChange,
  menuClassName,
}: {
  runtime: ModelRuntime;
  command: string;
  disabled?: boolean;
  onCommandChange: (command: string) => void;
  /** Raises the menus above a surrounding popover. */
  menuClassName?: string;
}) {
  const { t } = useTranslation("actors");
  const listed: ListedModelRuntime | null = runtime === "claude" ? null : runtime;
  // Listed when a menu first opens, so opening the editor never starts the CLI.
  const [listing, setListing] = useState<Listing>(
    listed ? { status: "idle" } : { status: "ready", models: CLAUDE_MODELS },
  );
  const load = useCallback(
    async (refresh: boolean) => {
      if (!listed) return;
      setListing({ status: "loading" });
      const response = await fetchRuntimeModels(listed, { refresh });
      setListing(
        response.ok
          ? { status: "ready", models: response.result.models }
          : { status: "failed", notInstalled: response.error.code === "runtime_not_installed" },
      );
    },
    [listed],
  );
  const loadOnOpen = (open: boolean) => {
    if (open && listing.status === "idle") void load(false);
  };

  const runtimeLabel = RUNTIME_INFO[runtime]?.label || runtime;
  const models = listing.status === "ready" ? listing.models : [];
  const model = readModel(command);
  const effort = readEffort(runtime, command);
  const fallback = models.find((item) => item.is_default);
  const current = models.find((item) => item.id === model) || (model ? undefined : fallback);
  const modelOptions = [
    {
      value: DEFAULT,
      label: fallback
        ? t("runtimeModelDefaultNamed", { runtime: runtimeLabel, name: fallback.label })
        : t("runtimeModelDefault", { runtime: runtimeLabel }),
    },
    ...models.map((item) => ({ value: item.id, label: item.label })),
    // A model the CLI no longer lists, or one typed into the command, stays selectable.
    ...(model && !models.some((item) => item.id === model) ? [{ value: model, label: model }] : []),
  ];
  // Without a known model, every effort the Runtime takes stays available.
  const efforts = current?.efforts || (runtime === "claude" ? CLAUDE_EFFORTS : []);
  const effortOptions = [
    {
      value: DEFAULT,
      label: current?.default_effort
        ? t("runtimeEffortDefaultNamed", { name: current.default_effort })
        : t("runtimeModelDefault", { runtime: runtimeLabel }),
    },
    ...efforts.map((item) => ({ value: item.value, label: item.value })),
    ...(effort && !efforts.some((item) => item.value === effort)
      ? [{ value: effort, label: effort }]
      : []),
  ];
  // An empty command runs the Runtime's default, so a choice is added to that.
  const apply = (next: { model: string; effort: string }) =>
    onCommandChange(
      withModelSelection(runtime, command.trim() || defaultCommandForRuntime(runtime), next),
    );
  const showEffort = hasSeparateEffort(runtime);
  const menuProps = { [MODEL_PICKER_MENU_ATTRIBUTE]: "" };

  const status =
    listing.status === "loading"
      ? t("runtimeModelsLoading", { runtime: runtimeLabel })
      : listing.status === "failed"
        ? listing.notInstalled
          ? t("runtimeModelsNotInstalled", { runtime: runtimeLabel })
          : t("runtimeModelsFailed", { runtime: runtimeLabel, flag: modelFlag(runtime) })
        : listed
          ? t("runtimeModelsHint", { runtime: runtimeLabel })
          : t("runtimeModelsAliasHint");

  return (
    <div className="mt-3 space-y-2" data-runtime-model-picker={runtime}>
      <div
        className={
          showEffort
            ? "grid grid-cols-1 gap-2 sm:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]"
            : "grid grid-cols-1 gap-2"
        }
      >
        <div className="min-w-0">
          <span className="mb-1.5 block text-xs font-medium text-[var(--color-text-muted)]">
            {t("runtimeModel")}
          </span>
          <SelectMenu
            ariaLabel={t("runtimeModel")}
            value={model || DEFAULT}
            options={modelOptions}
            disabled={disabled}
            align="start"
            className="min-h-10 w-full text-sm"
            contentClassName={menuClassName}
            contentProps={menuProps}
            onOpenChange={loadOnOpen}
            onChange={(value) => {
              const nextModel = value === DEFAULT ? "" : value;
              const target = models.find((item) => item.id === nextModel) || fallback;
              // An effort the newly chosen model does not support goes back to its default.
              const keepEffort =
                effort && (!target || target.efforts.some((item) => item.value === effort));
              apply({ model: nextModel, effort: keepEffort ? effort : "" });
            }}
          />
        </div>
        {showEffort ? (
          <div className="min-w-0">
            <span className="mb-1.5 block text-xs font-medium text-[var(--color-text-muted)]">
              {t("runtimeEffort")}
            </span>
            <SelectMenu
              ariaLabel={t("runtimeEffort")}
              value={effort || DEFAULT}
              options={effortOptions}
              disabled={disabled}
              align="start"
              className="min-h-10 w-full text-sm"
              contentClassName={menuClassName}
              contentProps={menuProps}
              onOpenChange={loadOnOpen}
              onChange={(value) => apply({ model, effort: value === DEFAULT ? "" : value })}
            />
          </div>
        ) : null}
      </div>
      <p role="status" className="text-xs leading-5 text-[var(--color-text-muted)]">
        {status}{" "}
        {listed && (listing.status === "ready" || listing.status === "failed") ? (
          <button
            type="button"
            className="font-medium text-[var(--color-text-secondary)] underline underline-offset-2 hover:text-[var(--color-text-primary)] disabled:opacity-50"
            disabled={disabled}
            onClick={() => void load(true)}
          >
            {t("runtimeModelsRefresh")}
          </button>
        ) : null}
      </p>
    </div>
  );
}
