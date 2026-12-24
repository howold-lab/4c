import type { SharedGroupAgent } from "../../types";
import { apiJson } from "../../services/api/base";

/** One person in a shared Group (CCCC_SHARED_GROUP_V1 §4), as this replica sees them. */
export type SharedMember = {
  handle: string;
  name: string;
  owner: boolean;
  removed: boolean;
  seq: number;
  /** Last contiguous event the member's device was verified to hold, by author. */
  received?: Record<string, number>;
};

export type SharedGroupSummary = {
  group_id: string;
  wire_group?: string;
  shared: boolean;
  owner?: boolean;
  handle?: string | null;
  read_only?: boolean;
  /** Asked the owner to be removed; read-only until the owner applies it. */
  leaving?: boolean;
  dissolved?: boolean;
  epoch?: number;
  members?: SharedMember[];
  agents?: SharedGroupAgent[];
  /** Choices about the shared folder that wait for this person; absent while it is busy. */
  folder_waiting?: number;
};

export type SharedJoining = { group_id: string; error: string | null; refused: boolean };

export type SharedStatus = {
  groups: SharedGroupSummary[];
  joining: SharedJoining[];
  addresses: string[];
};

export type SharedKey = {
  key_id: string;
  /** Older services do not support retrieving an existing invitation. */
  copy_status?: "ready" | "legacy" | "expired" | "exhausted" | "revoked";
  expires_at: string;
  max_uses: number | null;
  uses: number;
  revoked: boolean;
  created_at: string;
};

const PATH = "/api/v1/shared-groups";

export function isInvitation(text: string) {
  return text.trim().startsWith("cccc-group:");
}

/** 旧版邀请带群主地址，新版不需要。 */
export function hasSharedFolder(text: string) {
  return /^cccc-group:[^#\s]+(#workspace=[^#\s]+:\d+)?$/.test(text.trim());
}

export function readSharedStatus(groupId?: string) {
  return apiJson<SharedStatus>(groupId ? `${PATH}?group_id=${encodeURIComponent(groupId)}` : PATH);
}

export async function sharedAction<T>(action: string, body: Record<string, unknown>) {
  const post = (args: Record<string, unknown>) =>
    apiJson<T>(PATH, { method: "POST", body: JSON.stringify({ action, ...args }) });
  const result = await post(body);
  // Old daemons require null for unlimited uses. Only this validation failure
  // guarantees that the first request did not create a key.
  if (
    action === "invite" &&
    body.max_uses === 0 &&
    !result.ok &&
    result.error.code === "invalid_args" &&
    result.error.message === "max_uses must be a positive integer"
  ) {
    return post({ ...body, max_uses: null });
  }
  return result;
}

/** Seconds until a new key expires; 0 means it never does. */
export const KEY_LIFETIMES = [0, 3600, 86400, 604800] as const;
/** Instances that may join with a new key; 0 means unlimited. */
export const KEY_USES = [0, 1, 5, 20] as const;

export type WorkspaceReview = {
  branch: string;
  at: string;
  expected: string;
  files: string[];
  diff: string;
  truncated: boolean;
};

export type WorkspaceState = {
  available: boolean;
  active: boolean;
  owner: boolean;
  source?: string;
  path?: string;
  main?: string;
  branches?: Record<string, string>;
  watching?: string[];
  paths?: Record<string, string>;
  update_available?: boolean;
  updates?: Record<string, { revision: string; files: string[]; file_count: number }>;
  error?: string;
  endpoint?: string;
  review?: WorkspaceReview;
};

/** Too much disappeared from one folder at once, so nothing is deleted until someone decides. */
export type HeldDeletions = {
  /** Names the missing files, sent back with a confirmation. */
  id?: string | null;
  missing?: boolean;
  deleted?: number;
  examples?: string[];
};

export type LocalFolder = {
  agent: string;
  path: string;
  state: "starting" | "current" | "editing" | "held" | "blocked" | "error";
  detail: string | HeldDeletions | null;
  up_to_date: boolean;
};

export type FolderConflict = {
  id: string;
  path: string;
  other_path: string;
  kind: string;
  /** The version in the folder now, null if it is deleted. Sent back with the choice. */
  now: string | null;
  author: string;
  agent: string;
  other_author: string;
  other_agent: string;
  other_deleted: boolean;
  /** The file already equals the other version. */
  same: boolean;
  can_swap: boolean;
  can_keep_both: boolean;
  /** 正在合并的本机 Agent。 */
  merging?: string | null;
  /** 没有 Agent 合并，由人来选。 */
  choose?: boolean;
};

export type FolderComparison = FolderConflict & { diff: string | null; truncated: boolean };

export type FolderChangeKind = "edit" | "merge";
export type FolderFileChange = "added" | "changed" | "deleted" | "kept";

export type FolderHistoryFile = {
  path: string;
  change: FolderFileChange;
  /** 该文件当前是否仍是这次改动后的样子。 */
  latest?: boolean;
};

export type FolderHistoryEntry = {
  id: string;
  author: string;
  agent: string;
  /** 本机收到这次改动的时间（毫秒），不是对方改动的时间。 */
  received_at: number;
  kind: FolderChangeKind;
  files: FolderHistoryFile[];
  file_count: number;
  /** 这次改动之后又被改过的文件数；0 可直接整次退回，大于 0 需提醒。 */
  changed_since?: number;
};

export type FolderHistoryResult = {
  changes: FolderHistoryEntry[];
  next: string | null;
  /** 整次恢复时作为 now 传回的文件夹版本。 */
  version?: string | null;
};

export type FolderChangeOther = {
  author: string;
  agent: string;
  deleted: boolean;
  diff: string | null;
  truncated?: boolean;
};

export type FolderChangeDetail = {
  path: string;
  change: FolderFileChange;
  diff: string | null;
  truncated: boolean;
  /** 单文件恢复时作为 now 传回的当前文件版本。 */
  now: string | null;
  /** 当前文件是否仍是这次改动后的样子；false 表示之后又有人改过。 */
  latest: boolean;
  /** 仅合并记录才有：未直接采用的那一版与合并结果的对比。 */
  other: FolderChangeOther | null;
};

export type FolderRestoreResult = { files: number };

/** 后端在恢复前检测到文件夹或文件已变化时返回该错误，前端不应自动重试。 */
export function isChangedInMeantime(error: { code?: string; message?: string }) {
  return (
    /changed in the meantime/i.test(error.message ?? "") ||
    /changed_in_the_meantime/i.test(error.code ?? "")
  );
}

/** The folder that every member holds in full. */
export type FolderState = {
  /** 旧版文件夹还没升级时为 false。 */
  started?: boolean;
  /** 还没确认支持新版的成员。 */
  to_update?: string[];
  folders: LocalFolder[];
  conflicts?: FolderConflict[];
  conflict_count?: number;
  paused?: string[];
};

/** 去掉多余的文件头；只有一处改动时，也不需要行号标记。 */
export function compactDiff(diff: string) {
  const body = diff.replace(/^--- .*\n\+\+\+ .*\n/, "").trimEnd();
  return body.lastIndexOf("\n@@ ") < 0 ? body.replace(/^@@ .*\n/, "") : body;
}

/** 名字嵌进中文句子时，和相邻汉字之间留一个空格。 */
export function spaced(text: string) {
  return text
    .replace(/(\p{Script=Han})([\w@])/gu, "$1 $2")
    .replace(/([\w)])(\p{Script=Han})/gu, "$1 $2");
}

// The standalone CLI also reports transport and disk failures on stderr.
export function workspaceProblem(message: string) {
  if (/disk full|insufficient space|no space left|storage full/i.test(message))
    return "workspace.noSpace" as const;
  if (
    /install Git (?:for Windows )?to share|initialize Git workspace with SHA-256 support|xcrun: error|invalid active developer path/i.test(
      message,
    )
  )
    return "workspace.gitRequired" as const;
  if (
    /legacy workspace exporter|needs the previous exporter|previous workspace exporter failed/i.test(
      message,
    )
  )
    return "workspace.legacyImport" as const;
  if (/still arriving|is not ready/i.test(message)) return "folder.arriving" as const;
  if (/legacy workspace import/i.test(message)) return "workspace.importFailed" as const;
  if (
    /timed out|timeout|deadline|offline|connection (lost|refused)|unreachable|stream finished early|project is not shared/i.test(
      message,
    )
  )
    return "workspace.offline" as const;
  if (/branch publish: conflict/i.test(message)) return "workspace.diverged" as const;
  if (/conflict|stale review|branch moved/i.test(message)) return "workspace.stale" as const;
  if (/already exists|must not already exist|choose a workspace directory/i.test(message))
    return "workspace.chooseAnother" as const;
  if (/workspace command failed|workspace exited|request refused/i.test(message))
    return "workspace.unavailable" as const;
  return undefined;
}
