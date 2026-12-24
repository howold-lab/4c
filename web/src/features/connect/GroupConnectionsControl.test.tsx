// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import { GroupConnectionsControl } from "./GroupConnectionsControl";
import { sharedAction, type SharedKey } from "../sharedGroups/sharedGroupApi";
import { copyTextToClipboard } from "../../utils/copy";
import zhLayout from "../../i18n/locales/zh/layout.json";
import { useComposerStore } from "../../stores/useComposerStore";
import { useGroupStore } from "../../stores/useGroupStore";
import { useModalStore } from "../../stores/useModalStore";
import { useUIStore } from "../../stores/useUIStore";
import type { GroupMeta } from "../../types";

const mocks = vi.hoisted(() => ({
  request: vi.fn(),
  invalidate: vi.fn(),
  t: vi.fn((key: string) => key),
  existing: vi.fn(),
}));
vi.mock("../../services/api/base", () => ({
  apiJson: mocks.request,
  invalidateGroupsRead: mocks.invalidate,
  clearActorsReadOnlyRequest: vi.fn(),
  clearGroupsReadRequest: vi.fn(),
}));
vi.mock("../../utils/copy", () => ({ copyTextToClipboard: vi.fn(async () => true) }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: mocks.t, i18n: { language: "ja", resolvedLanguage: "ja" } }),
}));
const groups = [
  { group_id: "a", title: "Local A" },
  { group_id: "b", title: "Local B" },
] as GroupMeta[];
const status = {
  status: "ready",
  error_code: null,
  error_message: null,
  checked_at: new Date().toISOString(),
  links: [],
  expires_at: new Date(Date.now() + 120000).toISOString(),
  account_id: "member",
  account_origin: "https://account.test",
};
let root: ReturnType<typeof createRoot>, host: HTMLDivElement;
const buttons = () => [...document.querySelectorAll("button")];
const button = (key: string) =>
  buttons().find((b) => b.textContent === key || b.getAttribute("aria-label") === key)!;
const openConnections = (groupId = "a") =>
  act(async () => useModalStore.getState().setGroupConnections(groupId));
const groupSelect = () => document.querySelector<HTMLButtonElement>("[data-connect-group-select]")!;
/** The Group list is the shared dropdown now: open the menu, then pick the option. */
async function chooseGroup(groupId: string) {
  await act(async () => groupSelect().click());
  await act(async () =>
    document.querySelector<HTMLElement>(`[role="option"][data-value="${groupId}"]`)!.click(),
  );
}
async function render(enabled = true, groupId = "a") {
  await act(async () =>
    root.render(
      <GroupConnectionsControl
        enabled={enabled}
        groupId={groupId}
        groups={groups}
        onOpenAccount={() => {}}
        onOpenExistingSessions={mocks.existing}
      />,
    ),
  );
}
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  window.history.replaceState(null, "", "/");
  useModalStore.setState({ groupConnectionsId: null });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  mocks.request.mockReset().mockResolvedValue({ ok: true, result: status });
  vi.mocked(copyTextToClipboard).mockReset().mockResolvedValue(true);
  mocks.invalidate.mockReset();
  mocks.t.mockReset();
  mocks.existing.mockReset();
  vi.spyOn(window, "open").mockReturnValue(null);
  vi.stubGlobal(
    "confirm",
    vi.fn(() => true),
  );
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("offers a single-use one-day invitation and explains shared history", async () => {
  await openShared();
  expect(document.body.textContent).toContain("workspace.inviteHint");
  await act(async () => button("shared.createKey").click());
  const sent = mocks.request.mock.calls.flatMap(([, options]) =>
    options?.body ? [JSON.parse(options.body)] : [],
  );
  expect(sent).toContainEqual({
    action: "invite",
    group_id: "a",
    expires_in_seconds: 86400,
    max_uses: 1,
  });
});

it("uses legacy unlimited only after an explicit rejection of zero", async () => {
  const body = { group_id: "a", expires_in_seconds: 0, max_uses: 0 };
  const success = { ok: true, result: { key_id: "test" } };
  const invalid = {
    ok: false,
    error: { code: "invalid_args", message: "max_uses must be a positive integer" },
  };
  mocks.request.mockResolvedValueOnce(invalid).mockResolvedValueOnce(success);
  expect(await sharedAction("invite", body)).toEqual(success);
  expect(mocks.request.mock.calls.map(([, init]) => JSON.parse(init.body))).toEqual([
    { action: "invite", ...body },
    { action: "invite", ...body, max_uses: null },
  ]);
  mocks.request.mockClear();
  const timeout = { ok: false, error: { code: "network_error", message: "timeout" } };
  for (const response of [
    success,
    timeout,
    { ...invalid, error: { ...invalid.error, message: "bad expiry" } },
  ]) {
    mocks.request.mockResolvedValueOnce(response);
    expect(await sharedAction("invite", body)).toEqual(response);
    expect(mocks.request).toHaveBeenCalledTimes(1);
    mocks.request.mockClear();
  }
  mocks.request.mockResolvedValueOnce(invalid);
  expect(await sharedAction("invite", { ...body, max_uses: 5 })).toEqual(invalid);
  expect(mocks.request).toHaveBeenCalledTimes(1);
});

it.each(["a", "b"])(
  "applies a read-only status only to the matching open Group (%s)",
  async (groupId) => {
    const previous = useGroupStore.getState().groupDoc;
    const shared = { handle: "bob", read_only: false, people: [] };
    useGroupStore.getState().setGroupDoc({ group_id: groupId, shared_group: shared });
    try {
      mocks.request.mockResolvedValue({
        ok: true,
        result: {
          groups: [
            { group_id: "a", shared: true, handle: "bob", read_only: true, dissolved: true },
          ],
        },
      });
      await render();
      await openConnections();
      expect(document.body.textContent).toContain("shared.dissolved");
      expect(button("shared.stopSharing")).toBeUndefined();
      expect(button("shared.leave")).toBeUndefined();
      expect(useGroupStore.getState().groupDoc?.shared_group?.read_only).toBe(groupId === "a");
    } finally {
      useGroupStore.getState().setGroupDoc(previous);
    }
  },
);

const ownerStatus = {
  group_id: "a",
  shared: true,
  owner: true,
  handle: "alice",
  members: [{ handle: "bob", name: "Bob", owner: false, removed: false }],
};

async function openShared(owner = true, keys: SharedKey[] = []) {
  mocks.request.mockImplementation(async (path: string, init?: RequestInit) => {
    if (path.includes("?")) return { ok: true, result: { groups: [{ ...ownerStatus, owner }] } };
    if (path.endsWith("/actors")) return { ok: true, result: { actors: [] } };
    const { action } = JSON.parse(String(init?.body));
    if (action === "workspace_status" || action === "workspace_start")
      return { ok: true, result: { active: true, available: true, owner } };
    return { ok: true, result: { keys: [...keys] } };
  });
  await render();
  await openConnections();
  mocks.request.mockClear();
}

async function openOtherGroup() {
  await act(async () => button("groupConnections.otherGroupTab").click());
}

function invitation(copy_status?: SharedKey["copy_status"]): SharedKey {
  return {
    key_id: `sgk-${copy_status ?? "old"}`,
    copy_status,
    max_uses: 5,
    uses: 2,
    revoked: copy_status === "revoked",
    expires_at: "never",
    created_at: "2026-01-01T00:00:00Z",
  };
}

const folderKey = (id: string) => `cccc-group:${id}#workspace=192.168.1.5:3111`;
const displayedKey = () => document.querySelector<HTMLTextAreaElement>("textarea[readonly]");
const keyActions = () =>
  mocks.request.mock.calls.flatMap(([, options]) =>
    options?.body ? [JSON.parse(options.body)] : [],
  );

it("copies a ready invitation without rotating it or displaying its secret", async () => {
  const key = invitation("ready");
  await openShared(true, [key]);
  expect(copyTextToClipboard).not.toHaveBeenCalled();
  mocks.request.mockResolvedValueOnce({
    ok: true,
    result: { key: folderKey("fixture-secret"), key_id: key.key_id },
  });
  await act(async () => button("shared.copy").click());
  expect(keyActions()).toEqual([{ action: "copy_key", group_id: "a", key_id: key.key_id }]);
  expect(window.confirm).not.toHaveBeenCalled();
  expect(copyTextToClipboard).toHaveBeenCalledExactlyOnceWith(folderKey("fixture-secret"), null);
  expect(displayedKey()).toBeNull();
  expect(document.body.innerHTML).not.toContain(folderKey("fixture-secret"));
  expect(document.body.textContent).toContain("shared.copied");
});

it("resets a legacy invitation without copying until the owner chooses Copy", async () => {
  const old = invitation("legacy");
  const keys = [old];
  mocks.t.mockImplementation((key) =>
    key === "shared.resetConfirm" ? zhLayout.shared.resetConfirm : key,
  );
  await openShared(true, keys);
  expect(button("shared.copy").disabled).toBe(true);
  expect(document.body.textContent).toContain("shared.legacyCopyHint");
  await act(async () => button("shared.copy").click());
  expect(window.confirm).not.toHaveBeenCalled();
  vi.mocked(window.confirm).mockReturnValueOnce(false);
  await act(async () => button("shared.reset").click());
  expect(window.confirm).toHaveBeenCalledWith(zhLayout.shared.resetConfirm);
  expect(zhLayout.shared.resetConfirm).toContain("旧密钥将立即失效");
  expect(zhLayout.shared.resetConfirm).toContain("已加入的成员不受影响");
  expect(zhLayout.shared.resetConfirm).toContain("到期时间和剩余使用次数");
  expect(mocks.request).not.toHaveBeenCalled();
  expect(copyTextToClipboard).not.toHaveBeenCalled();

  const replacement = invitation("ready");
  keys[0] = replacement;
  const response = {
    ok: true,
    result: { key_id: replacement.key_id, key: folderKey("fixture-new") },
  };
  mocks.request.mockResolvedValueOnce(response);
  await act(async () => button("shared.reset").click());
  expect(keyActions()).toEqual([
    { action: "reset_key", group_id: "a", key_id: old.key_id, confirm: true },
    { action: "keys", group_id: "a" },
  ]);
  expect(button("shared.reset")).toBeUndefined();
  expect(copyTextToClipboard).not.toHaveBeenCalled();
  expect(document.body.innerHTML).not.toContain(folderKey("fixture-new"));
  expect(document.body.textContent).toContain("shared.resetDone");
  expect(document.body.textContent).not.toContain("shared.copied");
  expect(button("shared.copy").disabled).toBe(false);
  mocks.request.mockResolvedValueOnce(response);
  await act(async () => button("shared.copy").click());
  expect(keyActions().at(-1)).toEqual({
    action: "copy_key",
    group_id: "a",
    key_id: replacement.key_id,
  });
  expect(copyTextToClipboard).toHaveBeenCalledExactlyOnceWith(folderKey("fixture-new"), null);
  expect(document.body.textContent).toContain("shared.copied");
});

it("retries a failed clipboard write without retrieving or resetting the key again", async () => {
  const key = invitation("ready");
  await openShared(true, [key]);
  mocks.request.mockResolvedValueOnce({
    ok: true,
    result: { key_id: key.key_id, key: folderKey("manual-key") },
  });
  vi.mocked(copyTextToClipboard).mockResolvedValueOnce(false);
  await act(async () => button("shared.copy").click());
  const field = displayedKey();
  expect(field?.value).toBe(folderKey("manual-key"));
  expect(document.body.textContent).toContain("shared.copyManual");
  mocks.request.mockClear();
  await act(async () => button("shared.copyKey").click());
  expect(mocks.request).not.toHaveBeenCalled();
  expect(copyTextToClipboard).toHaveBeenLastCalledWith(folderKey("manual-key"), field);
  await act(async () => button("shared.revoke").click());
  expect(displayedKey()).toBeNull();
});

it("offers neither copy nor reset for invalid invitations and an older service", async () => {
  await openShared(true, [
    invitation("expired"),
    invitation("exhausted"),
    invitation("revoked"),
    invitation(),
  ]);
  expect(button("shared.copy")).toBeUndefined();
  expect(button("shared.reset")).toBeUndefined();
  for (const label of [
    "shared.expired",
    "shared.exhausted",
    "shared.revoked",
    "shared.updateToCopy",
  ]) {
    expect(document.body.textContent).toContain(label);
  }
  expect(mocks.request).not.toHaveBeenCalled();
  expect(copyTextToClipboard).not.toHaveBeenCalled();
});

it("discards manual copy text when the invitation runs out", async () => {
  vi.useFakeTimers();
  try {
    const keys = [invitation("ready")];
    await openShared(true, keys);
    mocks.request.mockResolvedValueOnce({
      ok: true,
      result: { key_id: keys[0].key_id, key: folderKey("temporary-key") },
    });
    vi.mocked(copyTextToClipboard).mockResolvedValueOnce(false);
    await act(async () => button("shared.copy").click());
    expect(displayedKey()?.value).toBe(folderKey("temporary-key"));
    keys[0] = { ...keys[0], copy_status: "exhausted", uses: 5 };
    await act(async () => vi.advanceTimersByTimeAsync(5000));
    expect(displayedKey()).toBeNull();
    expect(button("shared.copy")).toBeUndefined();
    expect(document.body.textContent).toContain("shared.exhausted");
  } finally {
    vi.useRealTimers();
  }
});

it("never copies a response that arrives after the panel has closed", async () => {
  await openShared(true, [invitation("ready")]);
  let finish!: (response: unknown) => void;
  mocks.request.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = resolve;
      }),
  );
  await act(async () => button("shared.copy").click());
  expect(button("shared.copy").disabled).toBe(true);
  await act(async () => button("Close").click());
  await act(async () => finish({ ok: true, result: { key_id: "sgk-ready", key: "late-key" } }));
  expect(copyTextToClipboard).not.toHaveBeenCalled();
  expect(displayedKey()).toBeNull();
});

it("does not echo a failed copy, issue a new invitation, or accept a mismatched key", async () => {
  await openShared(true, [invitation("ready")]);
  for (const response of [
    { ok: false, error: { code: "permission_denied", message: folderKey("fixture-secret") } },
    { ok: true, result: { key_id: "different", key: folderKey("fixture-secret") } },
  ]) {
    mocks.request.mockResolvedValueOnce(response);
    await act(async () => button("shared.copy").click());
    expect(document.body.textContent).not.toContain(folderKey("fixture-secret"));
    expect(document.body.textContent).toContain("shared.copyFailed");
    expect(document.body.textContent).not.toContain("shared.copied");
    expect(copyTextToClipboard).not.toHaveBeenCalled();
  }
  expect(keyActions().filter((request) => request.action !== "keys")).toEqual([
    { action: "copy_key", group_id: "a", key_id: "sgk-ready" },
    { action: "copy_key", group_id: "a", key_id: "sgk-ready" },
  ]);
});

it("confirms stopping in Chinese, keeps the local Group and never restores stale invitations", async () => {
  const previous = useGroupStore.getState();
  const composer = useComposerStore.getState();
  const refreshGroups = vi.fn(async () => {});
  const loadGroup = vi.fn(async () => {});
  const local = { group_id: "a", title: "Local A", active_scope_key: "project" };
  useGroupStore.setState({
    selectedGroupId: "a",
    groupDoc: {
      ...local,
      shared_group: { handle: "alice", read_only: false, people: ownerStatus.members },
    },
    refreshGroups,
    loadGroup,
  });
  useComposerStore.setState({ activeGroupId: "a", destGroupId: "a", toText: "user:bob" });
  const confirm = vi.mocked(window.confirm).mockReturnValueOnce(false);
  mocks.t.mockImplementation((key) => {
    if (key === "shared.stopSharing") return zhLayout.shared.stopSharing;
    if (key === "shared.stopSharingConfirm") return zhLayout.shared.stopSharingConfirm;
    return key;
  });
  try {
    await openShared();
    mocks.request.mockResolvedValueOnce({ ok: true, result: { key: folderKey("old-invite") } });
    await act(async () => button("shared.createKey").click());
    expect(document.querySelector<HTMLTextAreaElement>("textarea[readonly]")?.value).toBe(
      folderKey("old-invite"),
    );
    mocks.request.mockClear();
    await act(async () => button("停止共享").click());
    expect(confirm).toHaveBeenCalledWith(zhLayout.shared.stopSharingConfirm);
    expect(zhLayout.shared.stopSharingConfirm).toContain("旧邀请密钥全部失效");
    expect(mocks.request).not.toHaveBeenCalled();
    mocks.request.mockResolvedValueOnce({ ok: true, result: { group_id: "a", shared: false } });
    await act(async () => button("停止共享").click());
    expect(mocks.request).toHaveBeenCalledOnce();
    expect(JSON.parse(mocks.request.mock.calls[0][1].body)).toEqual({
      action: "stop_sharing",
      group_id: "a",
    });
    expect(mocks.invalidate).toHaveBeenCalledOnce();
    expect(refreshGroups).toHaveBeenCalledOnce();
    expect(loadGroup).toHaveBeenCalledWith("a");
    expect(useGroupStore.getState().groupDoc).toEqual(local);
    expect(useComposerStore.getState().toText).toBe("");
    expect(document.body.textContent).not.toContain("user:bob");
    expect(document.querySelector<HTMLTextAreaElement>("textarea[readonly]")).toBeNull();
    await act(async () => button("shared.share").click());
    // 共享后由服务端自动开启文件夹，页面不再单独发 workspace_start。
    expect(keyActions().some((req) => req.action === "workspace_start")).toBe(false);
    expect(button("shared.createKey")).toBeDefined();
    expect(document.querySelector<HTMLTextAreaElement>("textarea[readonly]")).toBeNull();
    expect(document.body.textContent).not.toContain("shared.copied");
  } finally {
    useGroupStore.setState(previous, true);
    useComposerStore.setState(composer, true);
  }
});

it.each([
  [
    { ok: false, error: { code: "forbidden", message: "Unknown shared Group action" } },
    "shared.stopUnsupported",
  ],
  [
    { ok: false, error: { code: "unknown_op", message: "unknown operation" } },
    "shared.stopUnsupported",
  ],
  [{ ok: true, result: { group_id: "b", shared: false } }, "shared.stopUnconfirmed"],
  [{ ok: false, error: { code: "NETWORK_ERROR", message: "timeout" } }, "timeout"],
] as const)(
  "never falls back to dissolve after an unsuccessful stop (%o)",
  async (response, error) => {
    await openShared();
    mocks.request.mockResolvedValueOnce(response);
    await act(async () => button("shared.stopSharing").click());
    expect(mocks.request).toHaveBeenCalledOnce();
    expect(JSON.parse(mocks.request.mock.calls[0][1].body).action).toBe("stop_sharing");
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(error);
    expect(button("shared.stopSharing").disabled).toBe(false);
    expect(button("shared.share")).toBeUndefined();
    expect(mocks.invalidate).not.toHaveBeenCalled();
  },
);

it("only offers leave to non-owners", async () => {
  await openShared(false);
  expect(button("shared.stopSharing")).toBeUndefined();
  const confirm = window.confirm;
  await act(async () => button("shared.leave").click());
  expect(confirm).toHaveBeenCalledWith("shared.leaveConfirm");
  expect(JSON.parse(mocks.request.mock.calls[0][1].body)).toEqual({
    action: "leave",
    group_id: "a",
  });
});

it("ignores an earlier poll after stopping and leaves a different open Group alone", async () => {
  const previous = useGroupStore.getState();
  const loadGroup = vi.fn(async () => {});
  const other = { group_id: "b", shared_group: { handle: "bob", read_only: false, people: [] } };
  useGroupStore.setState({
    selectedGroupId: "b",
    groupDoc: other,
    refreshGroups: vi.fn(async () => {}),
    loadGroup,
  });
  vi.useFakeTimers();
  try {
    await openShared();
    let finishPoll!: (result: unknown) => void;
    mocks.request.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishPoll = resolve;
        }),
    );
    await act(async () => vi.advanceTimersByTimeAsync(5000));
    mocks.request.mockResolvedValueOnce({ ok: true, result: { group_id: "a", shared: false } });
    await act(async () => button("shared.stopSharing").click());
    await act(async () => finishPoll({ ok: true, result: { groups: [ownerStatus] } }));
    expect(button("shared.share")).toBeDefined();
    expect(button("shared.stopSharing")).toBeUndefined();
    expect(document.body.textContent).not.toContain("user:bob");
    expect(useGroupStore.getState().groupDoc).toBe(other);
    expect(loadGroup).not.toHaveBeenCalled();
  } finally {
    vi.useRealTimers();
    useGroupStore.setState(previous, true);
  }
});

it("does not silently redirect an unsent draft to the local default audience", async () => {
  const previous = useGroupStore.getState();
  const composer = useComposerStore.getState();
  useGroupStore.setState({ refreshGroups: vi.fn(async () => {}) });
  useComposerStore.setState({
    activeGroupId: "a",
    destGroupId: "a",
    toText: "user:bob",
    composerText: "private draft",
  });
  try {
    await openShared();
    mocks.request.mockResolvedValueOnce({ ok: true, result: { group_id: "a", shared: false } });
    await act(async () => button("shared.stopSharing").click());
    expect(useComposerStore.getState()).toMatchObject({
      composerText: "private draft",
      toText: "user:bob",
    });
  } finally {
    useGroupStore.setState(previous, true);
    useComposerStore.setState(composer, true);
  }
});

it("uses the explicitly selected Group for an incoming invitation and leaves approval to the account website", async () => {
  const invitation = "11111111-1111-4111-8111-111111111111";
  window.history.replaceState(null, "", `/?connect_invite=${invitation}`);
  await render();
  expect(document.querySelector('[role="dialog"]')).not.toBeNull();
  await chooseGroup("b");
  const url = "https://account.test/connect/select?ticket=fixture";
  mocks.request.mockResolvedValueOnce({ ok: true, result: { url } });
  await act(async () => button("groupConnections.accept").click());
  const call = mocks.request.mock.calls.find(([, options]) => options.method === "POST")!;
  expect(JSON.parse(call[1].body)).toEqual({ group_id: "b", invitation });
  expect([...document.querySelectorAll("a")].some((a) => a.href === `${url}&lang=ja`)).toBe(true);
  expect(mocks.request.mock.calls.filter(([, options]) => options.method === "POST")).toHaveLength(
    1,
  );
  await act(async () => button("Close").click());
  expect(window.location.search).not.toContain("connect_invite");
  mocks.request.mockResolvedValue({ ok: true, result: status });
  await openConnections();
  expect(groupSelect()).toBeNull();
  expect(document.querySelector("h2")?.textContent).toContain("Local A");
  // 关闭跨组邀请后重新打开工作组连接，默认回到「邀请入群」，切到「联系另一个组」可发起跨组邀请。
  expect(button("shared.tab").getAttribute("aria-selected")).toBe("true");
  await openOtherGroup();
  expect(button("groupConnections.invite")).toBeDefined();
});

it("defaults to Invite to Group and keeps Account before Direct under Connect another Group", async () => {
  mocks.request.mockImplementation(async (path: string) => {
    if (path.startsWith("/api/v1/shared-groups")) {
      return { ok: true, result: { groups: [{ group_id: "a", shared: false }] } };
    }
    if (path.startsWith("/api/v1/connect/direct")) {
      return {
        ok: true,
        result: {
          relations: [],
          shared_invitations: [],
          capabilities: { reusable_invitations: true, invitation_revocation: true },
        },
      };
    }
    return { ok: true, result: status };
  });
  await render();
  await openConnections();
  expect(button("shared.tab").getAttribute("aria-selected")).toBe("true");
  expect(button("shared.share")).toBeDefined();

  await openOtherGroup();
  const channelButtons = [
    ...document.querySelectorAll<HTMLButtonElement>('[role="group"] button[aria-pressed]'),
  ];
  expect(channelButtons.map((item) => item.textContent)).toEqual([
    expect.stringContaining("direct.account"),
    expect.stringContaining("direct.title"),
  ]);
  expect(channelButtons[0]?.getAttribute("aria-pressed")).toBe("true");
  expect(button("groupConnections.invite")).toBeDefined();

  await act(async () => channelButtons[1]!.click());
  expect(channelButtons[1]?.getAttribute("aria-pressed")).toBe("true");
  expect(document.body.textContent).toContain("direct.startTitle");
});

it("discards a late Group response and stops accepting selection results after permission loss", async () => {
  let resolve: (value: unknown) => void = () => {};
  mocks.request.mockImplementationOnce(
    () =>
      new Promise((r) => {
        resolve = r;
      }),
  );
  await render();
  await openConnections();
  await openConnections("b");
  await act(async () =>
    resolve({ ok: true, result: { ...status, account_origin: "https://wrong.test" } }),
  );
  expect(
    [...document.querySelectorAll("a")].some((a) => a.href.startsWith("https://wrong.test")),
  ).toBe(false);
  await render(false);
  expect(document.querySelector('[role="dialog"]')).toBeNull();
});

it("clears sharing errors only after a successful fresh confirmation", async () => {
  mocks.request.mockResolvedValue({
    ok: true,
    result: {
      ...status,
      status: "unavailable",
      error_code: "connect_groups_unsupported",
      error_message: "Account needs an update",
    },
  });
  await render();
  await openConnections();
  await openOtherGroup();
  expect(document.body.textContent).toContain("groupConnections.unsupported");
  expect(document.body.textContent).not.toContain("groupConnections.empty");
  mocks.request.mockResolvedValue({ ok: true, result: status });
  await act(async () => button("groupConnections.refresh").click());
  expect(document.querySelector('[role="alert"]')).toBeNull();
  expect(document.body.textContent).toContain("groupConnections.empty");
  expect(button("groupConnections.invite").disabled).toBe(false);
});
it("expires a displayed confirmation even while the next GET is waiting", async () => {
  vi.useFakeTimers();
  try {
    let accountCalls = 0;
    mocks.request.mockImplementation((path: string) => {
      if (path.startsWith("/api/v1/shared-groups")) {
        return Promise.resolve({
          ok: true,
          result: { groups: [{ group_id: "a", shared: false }] },
        });
      }
      accountCalls += 1;
      if (accountCalls === 1) {
        return Promise.resolve({
          ok: true,
          result: { ...status, expires_at: new Date(Date.now() + 100).toISOString() },
        });
      }
      return new Promise(() => {});
    });
    await render();
    await openConnections();
    await openOtherGroup();
    expect(document.body.textContent).toContain("groupConnections.empty");
    await act(async () => vi.advanceTimersByTimeAsync(101));
    expect(document.body.textContent).not.toContain("groupConnections.empty");
    expect(document.body.textContent).toContain("groupConnections.syncFailed");
    expect(button("groupConnections.invite").disabled).toBe(true);
  } finally {
    vi.useRealTimers();
  }
});

it("links the menu's Group to its existing-session page, but not from an invitation review", async () => {
  // Only an administrator can add members, so others do not see a sentence that ends in the link.
  useUIStore.setState({ isWebAdmin: false, webReadOnly: false });
  await render(true, "a");
  await openConnections("b");
  expect(document.body.textContent).not.toContain("groupConnections.membersStaySeparate");
  await act(async () => useUIStore.setState({ isWebAdmin: true }));
  expect(document.body.textContent).toContain("groupConnections.membersStaySeparate");
  await act(async () => button("groupConnections.useExistingSessions").click());
  expect(mocks.existing).toHaveBeenCalledOnce();
  const [target, closeConnections] = mocks.existing.mock.calls[0];
  // The menu's Group wins over the selected chat; the dialog stays until navigation is allowed.
  expect(target).toBe("b");
  expect(document.querySelector('[role="dialog"]')).not.toBeNull();
  await act(async () => closeConnections());
  expect(document.querySelector('[role="dialog"]')).toBeNull();
  expect(useModalStore.getState().groupConnectionsId).toBeNull();

  const invitation = "11111111-1111-4111-8111-111111111111";
  window.history.replaceState(null, "", `/?connect_invite=${invitation}`);
  await act(async () => root.unmount());
  root = createRoot(host);
  await render();
  expect(document.querySelector('[role="dialog"]')).not.toBeNull();
  expect(button("groupConnections.useExistingSessions")).toBeUndefined();
  expect(window.location.search).toContain("connect_invite");
});

it("retains an invitation until administrator access and the Group list are available", async () => {
  const invitation = "11111111-1111-4111-8111-111111111111";
  window.history.replaceState(null, "", `/?connect_invite=${invitation}`);
  await render(false, "");
  expect(document.querySelector('[role="dialog"]')).toBeNull();
  expect(mocks.request).not.toHaveBeenCalled();
  await render(true, "");
  expect(groupSelect().dataset.value).toBe("a");
  expect(button("groupConnections.accept")).toBeDefined();
});

async function openWorkspace(owner: boolean) {
  const branch = "agent-bob";
  const snapshot = {
    branch,
    at: "draft-head",
    expected: "main-head",
    files: ["src/a.ts"],
    diff: "+const x=1",
    truncated: true,
  };
  const state = {
    owner,
    available: true,
    active: true,
    main: snapshot.expected,
    branches: { [branch]: snapshot.at },
    updates: { [branch]: { revision: snapshot.at, files: ["src/mobile.ts"], file_count: 2 } },
    path: owner ? undefined : "/work/project",
    update_available: !owner,
    watching: [],
  };
  mocks.request.mockImplementation(async (path: string, init?: RequestInit) => {
    if (path.includes("?group_id="))
      return { ok: true, result: { groups: [{ ...ownerStatus, owner }] } };
    if (path.endsWith("/actors")) return { ok: true, result: { actors: [] } };
    const { action } = JSON.parse(String(init?.body));
    if (action === "keys") return { ok: true, result: { keys: [] } };
    if (action === "workspace_review") return { ok: true, result: { ...state, review: snapshot } };
    return { ok: true, result: state };
  });
  await render();
  await openConnections();
  return snapshot;
}

it("publishes only the two reviewed revisions after owner confirmation", async () => {
  const { branch, at, expected, diff } = await openWorkspace(true);
  expect(button("workspace.fetch")).toBeUndefined();
  expect(button("workspace.publish")).toBeUndefined();
  await act(async () => button("workspace.review").click());
  expect(document.body.textContent).toContain(diff);
  expect(document.body.textContent).toContain("workspace.truncated");
  await act(async () => button("workspace.publish").click());
  expect(document.body.textContent).toContain(diff);
  expect(button("workspace.confirm.publish")).toBeDefined();
  await act(async () => button("common:cancel").click());
  expect(keyActions().some((req) => req.action === "workspace_publish")).toBe(false);
  expect(document.activeElement).toBe(button("workspace.publish"));
  await act(async () => button("workspace.publish").click());
  await act(async () => button("workspace.confirm.publish").click());
  expect(window.confirm).not.toHaveBeenCalled();
  expect(keyActions()).toContainEqual({
    action: "workspace_publish",
    group_id: "a",
    branch,
    at,
    expected,
  });
  expect(button("workspace.publish")).toBeUndefined();
});

it("shows members the synced folder and changed files without creating another copy", async () => {
  await openWorkspace(false);
  expect(document.body.textContent).toContain("/work/project");
  expect(document.body.textContent).toContain("workspace.newVersion");
  expect(button("workspace.fetch")).toBeUndefined();
  expect(button("workspace.review")).toBeUndefined();
  expect(button("workspace.stop")).toBeUndefined();
  await act(async () => button("workspace.files").click());
  expect(document.body.textContent).toContain("src/mobile.ts");
  expect(document.body.textContent).toContain("workspace.omitted");
  expect(keyActions().some((req) => req.action === "workspace_fetch")).toBe(false);
});

function mockWorkspace(owner: boolean, workspace: (action: string) => unknown) {
  mocks.request.mockImplementation(async (path: string, init?: RequestInit) => {
    if (path.includes("?group_id="))
      return { ok: true, result: { groups: [{ ...ownerStatus, owner }] } };
    if (path.endsWith("/actors")) return { ok: true, result: { actors: [] } };
    const { action } = JSON.parse(String(init?.body));
    if (action === "keys") return { ok: true, result: { keys: [] } };
    return workspace(action);
  });
}
const manualActions = ["workspace_start", "workspace_watch", "workspace_pause", "workspace_stop"];

it("prepares the folder without a switch and holds invitations until it is ready", async () => {
  mockWorkspace(true, () => ({
    ok: true,
    result: { active: false, owner: true, available: true },
  }));
  await render();
  await openConnections();
  expect(document.body.textContent).toContain("workspace.preparing");
  expect(document.body.textContent).toContain("shared.inviteSoon");
  expect(button("shared.createKey")).toBeUndefined();
  expect(button("workspace.start")).toBeUndefined();
  expect(keyActions().some((req) => manualActions.includes(req.action))).toBe(false);
});

it("retries a failed folder by reading its status only", async () => {
  let failed = true;
  mockWorkspace(true, (action) =>
    action === "workspace_status" && failed
      ? { ok: false, error: { code: "network_error", message: "timed out" } }
      : {
          ok: true,
          result: { active: true, owner: true, available: true, source: "/work/project" },
        },
  );
  await render();
  await openConnections();
  expect(document.body.textContent).toContain("workspace.offline");
  expect(button("shared.createKey")).toBeUndefined();
  failed = false;
  mocks.request.mockClear();
  await act(async () => button("workspace.retry").click());
  expect(keyActions().filter((req) => req.action?.startsWith("workspace_"))).toEqual([
    { action: "workspace_status", group_id: "a" },
  ]);
  expect(document.body.textContent).toContain("/work/project");
  expect(document.body.textContent).toContain("workspace.inviteHint");
  expect(button("shared.createKey")).toBeDefined();
});

it("never offers an invitation without a project on an older service", async () => {
  mockWorkspace(true, () => ({ ok: false, error: { code: "unknown_op", message: "unknown" } }));
  await render();
  await openConnections();
  expect(document.body.textContent).toContain("shared.folderUnavailable");
  expect(button("shared.createKey")).toBeUndefined();
  expect(keyActions().some((req) => req.action === "invite")).toBe(false);
});

it("shows the local agents' drafts read-only without directory controls", async () => {
  mockWorkspace(false, () => ({
    ok: true,
    result: {
      active: true,
      owner: false,
      available: true,
      path: "/work/draft",
      watching: ["local1"],
      paths: { local1: "/work/draft" },
    },
  }));
  await render();
  await openConnections();
  expect(document.querySelectorAll('button[title="/work/draft"]')).toHaveLength(1);
  expect(document.body.textContent).toContain("local1");
  for (const key of ["workspace.watch", "workspace.pause", "workspace.bind", "workspace.start"])
    expect(button(key)).toBeUndefined();
  expect(mocks.request.mock.calls.some(([path]) => String(path).endsWith("/attach"))).toBe(false);
  expect(keyActions().some((req) => manualActions.includes(req.action))).toBe(false);
});
