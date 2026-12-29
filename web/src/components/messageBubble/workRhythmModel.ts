import type { StreamingActivity } from "../../types";
import {
  isInternalReplyToolActivity,
  isPureThinkingActivity,
  stripShellEnvSetupPrefix,
  stripSilentStreamTokens,
} from "./streamSanitizers";

export {
  isInternalReplyToolActivity,
  isPureThinkingActivity,
  stripShellEnvSetupPrefix,
  stripSilentStreamTokens,
};

export const DEFAULT_CCCC_TOOL_LABELS: Record<string, string> = {
  actor: "Inspect members",
  actor_notes: "Member notes",
  agent_state: "Update state",
  backlog: "Update backlog",
  capability_search: "Search skills",
  capability_use: "Load skill",
  connect: "Cross-group link",
  context_get: "Read context",
  coordination: "Sync coordination",
  debug: "Diagnostics",
  file: "Read file",
  file_send: "Send attachment",
  group: "Group info",
  help: "Protocol help",
  message_deliver: "Deliver message",
  message_history: "Message history",
  presentation: "Update board",
  repo: "Repository",
  runtime_list: "Detect runtimes",
  task: "Update tasks",
  terminal: "Inspect terminal",
  tracker: "Track status",
};

export type WorkRhythmLevel = 1 | 2 | 3 | 4;

export const RHYTHM_LEVEL_HEIGHT_PX: Record<WorkRhythmLevel, number> = { 1: 2, 2: 5, 3: 9, 4: 13 };

export const MAX_WORK_RHYTHM_BEATS = 24;

export type WorkRhythmBeat = {
  level: WorkRhythmLevel;
  failed: boolean;
  /** 关联到时间线中的步骤 ID，供点击失败红柱直接定位。 */
  stepId?: string;
};

export type WorkTimelineStep = {
  id: string;
  kind: string;
  status: "running" | "completed" | "failed";
  /** 人话动词或概括短语（如「读取」「修改」「运行」、思考单行预览或人类可读工具名）。 */
  verb: string;
  /** 紧跟动词后的简短目标（如文件名、单行命令或查询词）。 */
  target: string;
  /** 仅用于摘要汇总的展示文案（不含冗长路径）。 */
  summaryLabel: string;
  diffAdded?: number;
  diffRemoved?: number;
  /** 规范化后的文件路径列表，用于同路径重复读取折叠与 patch 重置。 */
  normalizedPaths?: string[];
  /** 短文件名列表（basename），用于悬停摘要卡展示已修改文件。 */
  shortFileNames?: string[];
  /** 同路径连续/同阶段重复读取合并次数（仅 > 1 时显示 `×N` 徽标）。 */
  repeatCount?: number;
  /** 展开详情区上半部分的输入/命令/完整路径文本（思考步骤时存放完整推理正文）。 */
  inputDetail: string;
  /** 展开详情区下半部分的输出摘录文本（保留原始换行）。 */
  outputPreview: string;
};

export type WorkRhythmStageSummary = {
  reads: number;
  edits: number;
  commands: number;
  searches: number;
  thoughts: number;
  otherTools: number;
  failedCount: number;
  editedFiles: string[];
  firstFailedStep: { id: string; label: string } | null;
};

export type WorkTimelineTranslator = {
  toolLabel?: (toolKey: string, fallback: string) => string;
  verbLabel?: (
    verbKey: "read" | "patch" | "command" | "search" | "web" | "thinking",
    fallback: string,
  ) => string;
  failedLabel?: (label: string) => string;
};

function oneLine(value: string | undefined | null): string {
  return String(value || "")
    .replace(/\s+/g, " ")
    .trim();
}

function truncateLine(value: string, maxChars: number): string {
  const cleaned = oneLine(value);
  if (cleaned.length <= maxChars) return cleaned;
  return `${cleaned.slice(0, Math.max(0, maxChars - 1)).trimEnd()}…`;
}

export function normalizeStepFilePath(rawPath: string): string {
  return String(rawPath || "")
    .trim()
    .replace(/\\/g, "/")
    .replace(/^\.\/+/, "")
    .replace(/\/{2,}/g, "/")
    .replace(/\/+$/, "");
}

function basenameOf(pathValue: string): string {
  const trimmed = normalizeStepFilePath(pathValue);
  if (!trimmed) return "";
  const parts = trimmed.split("/");
  return parts[parts.length - 1] || trimmed;
}

function formatShortFileTarget(filePaths: readonly string[]): string {
  const clean = filePaths.map((p) => String(p || "").trim()).filter(Boolean);
  if (clean.length === 0) return "";
  const first = basenameOf(clean[0]);
  if (clean.length === 1) return first;
  return `${first} +${clean.length - 1}`;
}

export function cleanWorkToolSummary(
  value: string | undefined,
  resolveToolLabel?: (key: string, fallback: string) => string,
): { label: string; failed: boolean } {
  const rawTrimmed = String(value || "").trim();
  if (!rawTrimmed) return { label: "", failed: false };
  const failedMatch = /^failed:\s*([\s\S]+)$/i.exec(rawTrimmed);
  const failed = Boolean(failedMatch);
  let bodyRaw = (failedMatch ? failedMatch[1] : rawTrimmed).trim();
  bodyRaw = bodyRaw.replace(/^run\s+/i, "").trim();
  const body = oneLine(stripShellEnvSetupPrefix(bodyRaw));
  if (!body) return { label: "", failed };

  const ccccMatch = /^(?:mcp__?cccc__?)?cccc_([a-z0-9_]+)$/i.exec(body);
  if (ccccMatch) {
    const key = ccccMatch[1].toLowerCase();
    const fallback = DEFAULT_CCCC_TOOL_LABELS[key] || key.replace(/_/g, " ");
    return { label: resolveToolLabel ? resolveToolLabel(key, fallback) : fallback, failed };
  }
  const genericMcp = /^mcp__?([a-z0-9_-]+)__([a-z0-9_-]+)$/i.exec(body);
  if (genericMcp) {
    return { label: `${genericMcp[1]}:${genericMcp[2]}`, failed };
  }
  return { label: body, failed };
}

function normalizeStepStatus(
  status: string | undefined,
  kind: string,
  parsedFailed: boolean,
  isLive = false,
): WorkTimelineStep["status"] {
  const norm = String(status || "")
    .trim()
    .toLowerCase();
  if (norm === "failed" || norm === "error" || kind === "error" || parsedFailed) {
    return "failed";
  }
  if (isLive && norm !== "completed") {
    return "running";
  }
  if (norm === "started" || norm === "updated" || norm === "running") {
    return "running";
  }
  return "completed";
}

function inferSemanticKind(activity: {
  kind?: string;
  toolName?: string;
  command?: string;
  filePaths?: readonly string[];
  query?: string;
}): string {
  const kind = String(activity.kind || "")
    .trim()
    .toLowerCase();
  if (
    kind === "read" ||
    kind === "patch" ||
    kind === "command" ||
    kind === "search" ||
    kind === "web" ||
    kind === "thinking" ||
    kind === "commentary" ||
    kind === "error"
  ) {
    return kind;
  }
  const tool = String(activity.toolName || "")
    .trim()
    .toLowerCase();
  if (activity.command) return "command";
  if (/^(?:read|view|cat|get_file|read_file)/.test(tool)) return "read";
  if (/^(?:edit|write|patch|replace|apply_patch|multiedit)/.test(tool)) return "patch";
  if (/^(?:web_?search|web_?fetch|fetch_?url|search_?web)/.test(tool)) return "web";
  if (/^(?:grep|glob|find|search|ripgrep)/.test(tool)) return "search";
  return kind || "tool";
}

function resolveHumanVerbAndTarget(args: {
  kind: string;
  summary: string;
  toolName?: string;
  command?: string;
  filePaths?: readonly string[];
  query?: string;
  detail?: string;
  translator?: WorkTimelineTranslator;
}): { verb: string; target: string; summaryLabel: string; parsedFailed: boolean } {
  const verbOf = (
    key: "read" | "patch" | "command" | "search" | "web" | "thinking",
    fallback: string,
  ) => (args.translator?.verbLabel ? args.translator.verbLabel(key, fallback) : fallback);

  if (args.kind === "thinking") {
    const fullText = String(args.detail || args.summary || "").trim();
    const preview = truncateLine(fullText, 84);
    const thinkingLabel = verbOf("thinking", "Thought");
    return {
      verb: preview || thinkingLabel,
      target: "",
      summaryLabel: thinkingLabel,
      parsedFailed: false,
    };
  }

  const parsed = cleanWorkToolSummary(args.summary || args.toolName, args.translator?.toolLabel);

  const filePaths = Array.isArray(args.filePaths)
    ? args.filePaths.map((p) => String(p || "").trim()).filter(Boolean)
    : [];
  const command = oneLine(stripShellEnvSetupPrefix(args.command));
  const query = oneLine(args.query);
  const detailLine = oneLine(args.detail);

  if (args.kind === "read" && filePaths.length > 0) {
    const verb = verbOf("read", "Read");
    return {
      verb,
      target: formatShortFileTarget(filePaths),
      summaryLabel: `${verb} ${basenameOf(filePaths[0])}`,
      parsedFailed: parsed.failed,
    };
  }
  if (args.kind === "patch" && filePaths.length > 0) {
    const verb = verbOf("patch", "Edit");
    return {
      verb,
      target: formatShortFileTarget(filePaths),
      summaryLabel: `${verb} ${basenameOf(filePaths[0])}`,
      parsedFailed: parsed.failed,
    };
  }
  if (args.kind === "command" && command) {
    const verb = verbOf("command", "Run");
    return {
      verb,
      target: truncateLine(command, 68),
      summaryLabel: `${verb} ${truncateLine(command, 22)}`,
      parsedFailed: parsed.failed,
    };
  }
  if (args.kind === "search" && query) {
    const verb = verbOf("search", "Search");
    return {
      verb,
      target: truncateLine(query, 64),
      summaryLabel: `${verb} ${truncateLine(query, 20)}`,
      parsedFailed: parsed.failed,
    };
  }
  if (args.kind === "web" && (query || detailLine)) {
    const verb = verbOf("web", "Web");
    const rawTarget = query || detailLine;
    return {
      verb,
      target: truncateLine(rawTarget, 64),
      summaryLabel: `${verb} ${truncateLine(rawTarget, 20)}`,
      parsedFailed: parsed.failed,
    };
  }

  let target = "";
  if (command) {
    target = truncateLine(command, 68);
  } else if (filePaths.length > 0) {
    target = formatShortFileTarget(filePaths);
  } else if (query) {
    target = truncateLine(query, 64);
  } else if (detailLine && detailLine !== parsed.label) {
    target = truncateLine(detailLine, 68);
  }
  return {
    verb: parsed.label || args.kind || "Working",
    target,
    summaryLabel: parsed.label || args.kind || "Working",
    parsedFailed: parsed.failed,
  };
}

function buildInputDetail(args: {
  kind: string;
  command?: string;
  filePaths?: readonly string[];
  query?: string;
  detail?: string;
  summary?: string;
  target: string;
  verb: string;
}): string {
  if (args.kind === "thinking") {
    return String(args.detail || args.summary || "").trim();
  }
  const lines: string[] = [];
  const command = String(args.command || "").trim();
  const filePaths = Array.isArray(args.filePaths)
    ? args.filePaths.map((p) => String(p || "").trim()).filter(Boolean)
    : [];
  const query = String(args.query || "").trim();
  const detail = String(args.detail || "").trim();

  if (command) lines.push(`$ ${command}`);
  if (filePaths.length > 0) {
    const joined = filePaths.join("\n");
    if (filePaths.length > 1 || joined !== args.target || command) {
      lines.push(joined);
    }
  }
  if (query && query !== args.target) {
    lines.push(query);
  }
  if (
    detail &&
    detail !== args.verb &&
    detail !== args.target &&
    detail !== command &&
    detail !== query
  ) {
    lines.push(detail);
  }
  return lines.join("\n").trim();
}

export function buildWorkTimelineStepFromActivity(
  activity: StreamingActivity,
  translator?: WorkTimelineTranslator,
  options?: { isLive?: boolean },
): WorkTimelineStep {
  const kind = isPureThinkingActivity(activity)
    ? "thinking"
    : inferSemanticKind({
        kind: activity.kind,
        toolName: activity.tool_name,
        command: activity.command,
        filePaths: activity.file_paths,
        query: activity.query,
      });
  const normalizedPaths = Array.isArray(activity.file_paths)
    ? activity.file_paths.map(normalizeStepFilePath).filter(Boolean)
    : [];
  const shortFileNames = normalizedPaths.map(basenameOf).filter(Boolean);
  const { verb, target, summaryLabel, parsedFailed } = resolveHumanVerbAndTarget({
    kind,
    summary: activity.summary,
    toolName: activity.tool_name,
    command: activity.command,
    filePaths: activity.file_paths,
    query: activity.query,
    detail: activity.detail,
    translator,
  });
  const status = normalizeStepStatus(activity.status, kind, parsedFailed, options?.isLive);
  const inputDetail = buildInputDetail({
    kind,
    command: activity.command,
    filePaths: activity.file_paths,
    query: activity.query,
    detail: activity.detail,
    summary: activity.summary,
    target,
    verb,
  });
  const outputPreview = String(activity.output_preview || "").trim();
  const displayVerb =
    status === "failed" && translator?.failedLabel && !/^failed[:：]/i.test(verb)
      ? translator.failedLabel(verb)
      : verb;

  return {
    id: activity.id,
    kind,
    status,
    verb: displayVerb,
    target,
    summaryLabel,
    diffAdded: activity.diff_added,
    diffRemoved: activity.diff_removed,
    normalizedPaths: normalizedPaths.length > 0 ? normalizedPaths : undefined,
    shortFileNames: shortFileNames.length > 0 ? shortFileNames : undefined,
    inputDetail,
    outputPreview,
  };
}

/**
 * 同路径重复读取自动折叠计数（参考 Cindy `workActivityProjection.ts`）：
 * - 同阶段内多次 `read` 同一规范化文件路径自动合并为一条并累积 `repeatCount`（渲染为 `×N`）；
 * - 若期间对该文件发生了 `patch`（编辑），立即重置该路径的去重记录，
 *   确保「读取 → 编辑 → 再次读取验证」的因果先后清晰可见。
 */
export function collapseRepeatedReadSteps(steps: readonly WorkTimelineStep[]): WorkTimelineStep[] {
  const result: WorkTimelineStep[] = [];
  const readIdxByPath = new Map<string, number>();

  for (const step of steps) {
    if (
      step.kind === "read" &&
      step.status !== "failed" &&
      step.normalizedPaths &&
      step.normalizedPaths.length === 1
    ) {
      const normPath = step.normalizedPaths[0];
      const existingIdx = readIdxByPath.get(normPath);
      if (existingIdx !== undefined) {
        const prev = result[existingIdx];
        result[existingIdx] = {
          ...prev,
          status: step.status === "running" ? "running" : prev.status,
          repeatCount: (prev.repeatCount ?? 1) + (step.repeatCount ?? 1),
          inputDetail: step.inputDetail || prev.inputDetail,
          outputPreview: step.outputPreview || prev.outputPreview,
        };
        continue;
      }
      readIdxByPath.set(normPath, result.length);
      result.push(step);
      continue;
    }

    if (step.kind === "patch") {
      if (step.normalizedPaths && step.normalizedPaths.length > 0) {
        for (const p of step.normalizedPaths) {
          readIdxByPath.delete(p);
        }
      } else {
        readIdxByPath.clear();
      }
    }

    result.push(step);
  }

  return result;
}

/**
 * 构建已落盘消息的完整时间线：
 * 1) 保留真实时间序中的思考步骤与工具步骤（按原序穿插）；
 * 2) 隐去同工具重试成功前的瞬时失败重试噪声；
 * 3) 对同路径重复 `read` 自动合并为 `×N`（遇 `patch` 重置）；
 * 4) 旧数据无 `thinking` 活动但传入 `fallbackThoughtText` 时向后兼容补入思考步。
 */
export function buildSettledWorkTimelineSteps(
  activities: readonly StreamingActivity[],
  translator?: WorkTimelineTranslator,
  options?: { fallbackThoughtText?: string },
): {
  steps: WorkTimelineStep[];
  toolSteps: WorkTimelineStep[];
  rawToolActivities: StreamingActivity[];
  hasThinkingStep: boolean;
} {
  const rawEntries = Array.isArray(activities)
    ? activities.filter((item) => {
        if (!item) return false;
        if (item.kind === "plan" || item.kind === "queued" || isInternalReplyToolActivity(item)) {
          return false;
        }
        if (isPureThinkingActivity(item)) {
          return Boolean(String(item.detail || item.summary || "").trim());
        }
        return Boolean(
          cleanWorkToolSummary(item.summary || item.tool_name, translator?.toolLabel).label,
        );
      })
    : [];

  const rawToolActivities = rawEntries.filter((item) => !isPureThinkingActivity(item));
  const builtAll = rawEntries.map((item) =>
    buildWorkTimelineStepFromActivity(item, translator, { isLive: false }),
  );

  const succeededToolLabels = new Set<string>();
  for (const step of builtAll) {
    if (step.kind !== "thinking" && step.status !== "failed") {
      succeededToolLabels.add(step.summaryLabel);
    }
  }
  const withoutTransientRetries = builtAll.filter(
    (step) =>
      step.kind === "thinking" ||
      !(step.status === "failed" && succeededToolLabels.has(step.summaryLabel)),
  );

  const hasEmbeddedThinking = withoutTransientRetries.some((step) => step.kind === "thinking");
  const fallbackThought = String(options?.fallbackThoughtText || "").trim();
  const withFallbackThought =
    !hasEmbeddedThinking && fallbackThought
      ? [
          buildWorkTimelineStepFromActivity(
            {
              id: "fallback-thought",
              kind: "thinking",
              status: "completed",
              summary: truncateLine(fallbackThought, 84),
              detail: fallbackThought,
            },
            translator,
            { isLive: false },
          ),
          ...withoutTransientRetries,
        ]
      : withoutTransientRetries;

  const steps = collapseRepeatedReadSteps(withFallbackThought);
  const toolSteps = steps.filter((step) => step.kind !== "thinking");
  return {
    steps,
    toolSteps,
    rawToolActivities,
    hasThinkingStep: steps.some((step) => step.kind === "thinking"),
  };
}

export function buildWorkRhythmStageSummary(
  steps: readonly WorkTimelineStep[],
): WorkRhythmStageSummary {
  let reads = 0;
  let edits = 0;
  let commands = 0;
  let searches = 0;
  let thoughts = 0;
  let otherTools = 0;
  let failedCount = 0;
  const editedFiles: string[] = [];
  let firstFailedStep: { id: string; label: string } | null = null;

  for (const step of steps) {
    const count = step.repeatCount ?? 1;
    if (step.status === "failed") {
      failedCount += 1;
      if (!firstFailedStep) {
        const label = step.target ? `${step.verb} ${step.target}` : step.verb;
        firstFailedStep = { id: step.id, label: truncateLine(label, 52) };
      }
    }
    switch (step.kind) {
      case "thinking":
      case "commentary":
        thoughts += 1;
        break;
      case "read":
        reads += count;
        break;
      case "patch":
        edits += 1;
        for (const name of step.shortFileNames ?? []) {
          if (name && !editedFiles.includes(name)) editedFiles.push(name);
        }
        break;
      case "command":
        commands += 1;
        break;
      case "search":
      case "web":
        searches += 1;
        break;
      default:
        otherTools += 1;
        break;
    }
  }

  return {
    reads,
    edits,
    commands,
    searches,
    thoughts,
    otherTools,
    failedCount,
    editedFiles,
    firstFailedStep,
  };
}

function levelForActivity(activity: StreamingActivity): WorkRhythmBeat {
  const kind = inferSemanticKind({
    kind: activity.kind,
    toolName: activity.tool_name,
    command: activity.command,
    filePaths: activity.file_paths,
    query: activity.query,
  });
  const statusNorm = String(activity.status || "")
    .trim()
    .toLowerCase();
  const failed =
    statusNorm === "failed" ||
    statusNorm === "error" ||
    kind === "error" ||
    /^failed:/i.test(String(activity.summary || "").trim());

  let level: WorkRhythmLevel;
  if (kind === "patch") {
    level = 4;
  } else if (kind === "command" || kind === "tool" || kind === "error") {
    level = 3;
  } else if (kind === "read" || kind === "search" || kind === "web") {
    level = 2;
  } else {
    level = 1;
  }
  return { level, failed, stepId: activity.id };
}

/**
 * 参考 Cindy `buildWorkRhythm`：根据本轮真实步骤映射 4 级柱高（最多采样 24 根），
 * 并在每根节拍柱上保留对应 `stepId`（降采样桶内优先保留失败步 ID），支持点击失败红柱精准定位。
 */
export function buildWorkRhythm(
  activities: readonly StreamingActivity[],
  hasThought = false,
): WorkRhythmBeat[] {
  const rawBeats: WorkRhythmBeat[] = [];
  const hasExplicitThinking = (Array.isArray(activities) ? activities : []).some(
    (item) => item && isPureThinkingActivity(item),
  );
  if (hasThought && !hasExplicitThinking) {
    rawBeats.push({ level: 1, failed: false, stepId: "fallback-thought" });
  }
  for (const item of Array.isArray(activities) ? activities : []) {
    if (!item) continue;
    if (item.kind === "plan" || item.kind === "queued" || isInternalReplyToolActivity(item)) {
      continue;
    }
    if (isPureThinkingActivity(item)) {
      if (rawBeats.length === 0 || rawBeats[rawBeats.length - 1]?.level !== 1) {
        rawBeats.push({ level: 1, failed: false, stepId: item.id });
      }
      continue;
    }
    rawBeats.push(levelForActivity(item));
  }

  if (rawBeats.length === 0) {
    return hasThought
      ? [
          { level: 1, failed: false },
          { level: 1, failed: false },
          { level: 1, failed: false },
        ]
      : [];
  }

  if (rawBeats.length === 1 && rawBeats[0].level === 1 && !rawBeats[0].failed) {
    return [
      { level: 1, failed: false, stepId: rawBeats[0].stepId },
      { level: 1, failed: false, stepId: rawBeats[0].stepId },
      { level: 1, failed: false, stepId: rawBeats[0].stepId },
    ];
  }

  if (rawBeats.length <= MAX_WORK_RHYTHM_BEATS) {
    return rawBeats;
  }

  const sampled: WorkRhythmBeat[] = [];
  const bucketSize = rawBeats.length / MAX_WORK_RHYTHM_BEATS;
  for (let i = 0; i < MAX_WORK_RHYTHM_BEATS; i += 1) {
    const start = Math.floor(i * bucketSize);
    const end = Math.max(start + 1, Math.floor((i + 1) * bucketSize));
    let maxLevel: WorkRhythmLevel = 1;
    let anyFailed = false;
    let failedStepId: string | undefined;
    let leadStepId: string | undefined;
    for (let j = start; j < end && j < rawBeats.length; j += 1) {
      const beat = rawBeats[j];
      if (beat.level > maxLevel) {
        maxLevel = beat.level;
        leadStepId = beat.stepId;
      }
      if (beat.failed) {
        anyFailed = true;
        if (!failedStepId && beat.stepId) failedStepId = beat.stepId;
      }
    }
    sampled.push({ level: maxLevel, failed: anyFailed, stepId: failedStepId ?? leadStepId });
  }
  return sampled;
}
