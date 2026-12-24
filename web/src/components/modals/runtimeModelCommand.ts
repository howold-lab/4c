// A member's model and reasoning effort live in its launch command, which stays the
// single source of truth:
// - Codex: `-m <model>` and `-c model_reasoning_effort=<effort>`
// - Claude: `--model <model>` and `--effort <effort>`
// - Antigravity: `--model <model>`; a reasoning level is part of the model ID.

import type { Actor } from "../../types";

export type ModelRuntime = "codex" | "claude" | "antigravity";

export function isModelRuntime(runtime: string): runtime is ModelRuntime {
  return runtime === "codex" || runtime === "claude" || runtime === "antigravity";
}

/** Whether the Runtime takes a reasoning effort apart from its model. */
export function hasSeparateEffort(runtime: ModelRuntime): boolean {
  return runtime !== "antigravity";
}

/** The flag a user would type to choose a model by hand. */
export function modelFlag(runtime: ModelRuntime): string {
  return runtime === "codex" ? "-m" : "--model";
}

const MODEL_ARG = /(?:^|\s)(?:-m|--model)(?:\s+|=)(["']?)([^\s"']+)\1(?=\s|$)/;
const MODEL_ARGS = /\s+(?:-m|--model)(?:\s+|=)(["']?)[^\s"']+\1(?=\s|$)/g;
const CODEX_EFFORT_ARG =
  /(?:^|\s)(?:-c|--config)\s+(["']?)model_reasoning_effort=(["']?)([A-Za-z_-]+)\2\1(?=\s|$)/;
const CODEX_EFFORT_ARGS =
  /\s+(?:-c|--config)\s+(["']?)model_reasoning_effort=(["']?)[A-Za-z_-]+\2\1(?=\s|$)/g;
const CLAUDE_EFFORT_ARG = /(?:^|\s)--effort(?:\s+|=)(["']?)([A-Za-z_-]+)\1(?=\s|$)/;
const CLAUDE_EFFORT_ARGS = /\s+--effort(?:\s+|=)(["']?)[A-Za-z_-]+\1(?=\s|$)/g;

export function readModel(command: string): string {
  return MODEL_ARG.exec(command)?.[2] || "";
}

export function readEffort(runtime: ModelRuntime, command: string): string {
  if (runtime === "codex") return CODEX_EFFORT_ARG.exec(command)?.[3] || "";
  if (runtime === "claude") return CLAUDE_EFFORT_ARG.exec(command)?.[2] || "";
  return "";
}

/** Replace the command's model and effort; an empty value leaves the choice to the Runtime. */
export function withModelSelection(
  runtime: ModelRuntime,
  command: string,
  selection: { model: string; effort: string },
): string {
  let next = command.replace(MODEL_ARGS, "");
  if (runtime === "codex") next = next.replace(CODEX_EFFORT_ARGS, "");
  if (runtime === "claude") next = next.replace(CLAUDE_EFFORT_ARGS, "");
  next = next.trim();
  const model = selection.model.trim();
  const effort = hasSeparateEffort(runtime) ? selection.effort.trim() : "";
  if (model && /^[^\s"']+$/.test(model)) next += ` ${modelFlag(runtime)} ${model}`;
  if (effort && /^[A-Za-z_-]+$/.test(effort)) {
    next += runtime === "codex" ? ` -c model_reasoning_effort=${effort}` : ` --effort ${effort}`;
  }
  return next;
}

/** Whether the member's model can be switched from its toolbar. */
export function canSwitchActorModel(actor: Actor): boolean {
  const runtime = String(actor.runtime || "");
  const mode = actor.runtime_mode || "default";
  return (
    isModelRuntime(runtime) &&
    (runtime === "antigravity" || mode !== "acp") &&
    // A linked Runtime Profile owns the command; it is changed in the Profile.
    !String(actor.profile_id || "").trim()
  );
}
