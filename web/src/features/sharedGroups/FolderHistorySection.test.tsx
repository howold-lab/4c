// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import common from "../../i18n/locales/zh/common.json";
import layout from "../../i18n/locales/zh/layout.json";
import { FolderHistorySection } from "./FolderHistorySection";
import * as sharedGroupApi from "./sharedGroupApi";

const i18n = createInstance();
let host: HTMLDivElement;
let root: Root;

beforeAll(async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  await i18n.init({
    lng: "zh",
    defaultNS: "layout",
    resources: { zh: { layout, common } },
    interpolation: { escapeValue: false },
  });
});

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});

afterEach(() => {
  vi.restoreAllMocks();
  act(() => root.unmount());
  host.remove();
});

function renderSection(onRestored = vi.fn().mockResolvedValue(undefined)) {
  act(() => {
    root.render(
      <I18nextProvider i18n={i18n}>
        <FolderHistorySection
          groupId="g_test"
          person={(handle) => (handle === "me" ? "你" : handle === "bob" ? "Bob" : handle)}
          actorName={(agent) => (agent === "codex-1" ? "前端" : agent)}
          disabled={false}
          onRestored={onRestored}
        />
      </I18nextProvider>,
    );
  });
  return { onRestored };
}

function findButtonByText(text: string) {
  return [...host.querySelectorAll("button")].find((button) => button.textContent?.includes(text));
}

describe("FolderHistorySection", () => {
  it("默认折叠不发请求；展开后区分自动合并与手动合并，并走服务端 kind=merge 筛选与翻页", async () => {
    const now = Date.now();
    const spy = vi
      .spyOn(sharedGroupApi, "sharedAction")
      .mockImplementation(async (action, body) => {
        if (action === "folder_history" && !body.kind && !body.before) {
          return {
            ok: true,
            result: {
              version: "v10",
              next: "cursor-1",
              changes: [
                {
                  id: "c_auto_merge",
                  author: "me",
                  agent: "codex-1",
                  received_at: now - 120_000,
                  kind: "merge",
                  files: [
                    { path: "src/app.ts", change: "changed", latest: true },
                    { path: "src/new.ts", change: "added", latest: true },
                  ],
                  file_count: 23,
                  changed_since: 0,
                },
                {
                  id: "c_user_merge",
                  author: "bob",
                  agent: "user",
                  received_at: now - 240_000,
                  kind: "merge",
                  files: [{ path: "README.md", change: "changed", latest: true }],
                  file_count: 1,
                  changed_since: 0,
                },
              ],
            },
          };
        }
        if (action === "folder_history" && body.kind === "merge" && !body.before) {
          return {
            ok: true,
            result: {
              version: "v10",
              next: "merge-p2",
              changes: [
                {
                  id: "c_auto_merge",
                  author: "me",
                  agent: "codex-1",
                  received_at: now - 120_000,
                  kind: "merge",
                  files: [{ path: "src/app.ts", change: "changed", latest: true }],
                  file_count: 1,
                  changed_since: 0,
                },
              ],
            },
          };
        }
        if (action === "folder_history" && body.kind === "merge" && body.before === "merge-p2") {
          return {
            ok: true,
            result: {
              version: "v9",
              next: null,
              changes: [
                {
                  id: "c_old_merge",
                  author: "bob",
                  agent: "user",
                  received_at: now - 600_000,
                  kind: "merge",
                  files: [{ path: "old-merge.txt", change: "changed", latest: false }],
                  file_count: 1,
                  changed_since: 1,
                },
              ],
            },
          };
        }
        return { ok: false, error: { code: "unexpected", message: "unexpected" } };
      });

    renderSection();
    expect(spy).not.toHaveBeenCalled();

    const toggle = findButtonByText(layout.folder.history.title);
    expect(toggle?.getAttribute("aria-expanded")).toBe("false");
    await act(async () => {
      toggle!.click();
    });

    expect(spy).toHaveBeenCalledWith("folder_history", { group_id: "g_test" });
    const rows = [...host.querySelector("ul")!.children];
    expect(rows[0].textContent).toContain("自动合并");
    expect(rows[0].textContent).toContain("你 · 前端");
    // agent === "user" 的合并不能标成「自动合并」
    expect(rows[1].textContent).toContain("合并");
    expect(rows[1].textContent).not.toContain("自动合并");
    expect(rows[1].textContent).toContain("Bob");
    expect(host.textContent).toContain("收到");
    expect(host.textContent).not.toContain("修改于");
    expect(host.textContent).toContain("还有 21 个文件未列出");

    // 点击「合并」筛选触发后端带 kind: "merge" 重新拉取
    const filterMergeBtn = [...host.querySelectorAll("button")].find(
      (btn) => btn.getAttribute("aria-pressed") !== null && btn.textContent?.trim() === "合并",
    );
    await act(async () => {
      filterMergeBtn!.click();
    });
    expect(spy).toHaveBeenCalledWith("folder_history", { group_id: "g_test", kind: "merge" });

    // 合并筛选下翻页照常带上 kind: "merge" 和 before
    await act(async () => {
      findButtonByText(layout.folder.history.loadMore)!.click();
    });
    expect(spy).toHaveBeenCalledWith("folder_history", {
      group_id: "g_test",
      kind: "merge",
      before: "merge-p2",
    });
    expect(host.textContent).toContain("old-merge.txt");
    expect(findButtonByText(layout.folder.history.loadMore)).toBeUndefined();
  });

  it("处理 kept 保持现状、other 独立 truncated 与无 other 的合并记录", async () => {
    const onRestored = vi.fn().mockResolvedValue(undefined);
    const spy = vi
      .spyOn(sharedGroupApi, "sharedAction")
      .mockImplementation(async (action, body) => {
        if (action === "folder_history") {
          return {
            ok: true,
            result: {
              version: "v2",
              next: null,
              changes: [
                {
                  id: "c_kept",
                  author: "me",
                  agent: "codex-1",
                  received_at: Date.now() - 10_000,
                  kind: "merge",
                  files: [
                    { path: "src/kept.ts", change: "kept", latest: true },
                    { path: "src/renamed.ts", change: "changed", latest: true },
                  ],
                  file_count: 2,
                  changed_since: 0,
                },
              ],
            },
          };
        }
        if (action === "folder_change" && body.path === "src/kept.ts") {
          return {
            ok: true,
            result: {
              path: "src/kept.ts",
              change: "kept",
              diff: null,
              truncated: false,
              now: "blob-kept",
              latest: true,
              other: {
                author: "bob",
                agent: "user",
                deleted: false,
                diff: "--- a/src/kept.ts\n+++ b/src/kept.ts\n@@ -1 +1 @@\n-current\n+bob-idea",
                truncated: true,
              },
            },
          };
        }
        if (action === "folder_change" && body.path === "src/renamed.ts") {
          return {
            ok: true,
            result: {
              path: "src/renamed.ts",
              change: "changed",
              diff: "--- a/src/renamed.ts\n+++ b/src/renamed.ts\n@@ -1 +1 @@\n-old\n+new",
              truncated: false,
              now: "blob-renamed",
              latest: true,
              other: null,
            },
          };
        }
        if (action === "folder_restore") {
          return { ok: true, result: { files: 1 } };
        }
        return { ok: false, error: { code: "unexpected", message: "unexpected" } };
      });

    renderSection(onRestored);
    await act(async () => {
      findButtonByText(layout.folder.history.title)!.click();
    });
    expect(host.textContent).toContain("保持原样");

    // 点开 kept 文件：默认切到 other tab、展示 other 自己的 truncated，且不显示无效的「退回改动前」
    await act(async () => {
      findButtonByText("src/kept.ts")!.click();
    });
    expect(host.textContent).toContain("+bob-idea");
    expect(host.textContent).toContain(layout.workspace.truncated);
    expect(findButtonByText(layout.folder.history.restoreBefore)).toBeUndefined();
    expect(findButtonByText("改用 Bob 的版本")).toBeTruthy();

    // 切到「合并改动」tab 时显示「保留了原文件」且不显示 other 的截断提示
    await act(async () => {
      findButtonByText(layout.folder.history.mergeDiff)!.click();
    });
    expect(host.textContent).toContain(layout.folder.history.keptNoChange);
    expect(host.textContent).not.toContain(layout.workspace.truncated);

    // 点开没有 other 的合并文件（如改名冲突）：不显示「改用对方版本」
    await act(async () => {
      findButtonByText("src/renamed.ts")!.click();
    });
    expect(host.textContent).toContain("+new");
    expect(findButtonByText(layout.folder.history.restoreBefore)).toBeTruthy();

    // kept 文件一键改用对方版本（latest=true 无需确认）
    await act(async () => {
      findButtonByText("改用 Bob 的版本")!.click();
    });
    expect(spy).toHaveBeenCalledWith("folder_restore", {
      group_id: "g_test",
      id: "c_kept",
      path: "src/kept.ts",
      to: "other",
      now: "blob-kept",
    });
    expect(onRestored).toHaveBeenCalledTimes(1);
  });

  it("latest=false 时先明确警告并要求确认，且遇到 this changed in the meantime 不自动重试", async () => {
    let restoreCalls = 0;
    const spy = vi.spyOn(sharedGroupApi, "sharedAction").mockImplementation(async (action) => {
      if (action === "folder_history") {
        return {
          ok: true,
          result: {
            version: "v5",
            next: null,
            changes: [
              {
                id: "c_1",
                author: "me",
                agent: "user",
                received_at: Date.now() - 60_000,
                kind: "edit",
                files: [{ path: "assets/logo.png", change: "changed", latest: false }],
                file_count: 1,
                changed_since: 1,
              },
            ],
          },
        };
      }
      if (action === "folder_change") {
        return {
          ok: true,
          result: {
            path: "assets/logo.png",
            change: "changed",
            diff: null,
            truncated: false,
            now: "blob-old",
            latest: false,
            other: null,
          },
        };
      }
      if (action === "folder_restore") {
        restoreCalls++;
        return { ok: false, error: { code: "conflict", message: "this changed in the meantime" } };
      }
      return { ok: false, error: { code: "unexpected", message: "unexpected" } };
    });

    renderSection();
    await act(async () => {
      findButtonByText(layout.folder.history.title)!.click();
    });
    await act(async () => {
      findButtonByText("assets/logo.png")!.click();
    });

    expect(host.textContent).toContain(layout.folder.noPreview);
    expect(host.textContent).toContain(layout.folder.history.notLatest);

    await act(async () => {
      findButtonByText(layout.folder.history.restoreBefore)!.click();
    });
    expect(restoreCalls).toBe(0);
    expect(host.textContent).toContain(layout.folder.history.confirmNotLatest);

    await act(async () => {
      findButtonByText(layout.folder.history.confirmRestore)!.click();
    });
    expect(restoreCalls).toBe(1);
    expect(host.textContent).toContain(layout.folder.history.stale);

    const historyCallsBefore = spy.mock.calls.filter(([a]) => a === "folder_history").length;
    const changeCallsBefore = spy.mock.calls.filter(([a]) => a === "folder_change").length;
    const refreshButtons = [...host.querySelectorAll("button")].filter(
      (btn) => btn.textContent?.trim() === layout.folder.history.refresh,
    );
    await act(async () => {
      refreshButtons[0].click();
    });
    expect(spy.mock.calls.filter(([a]) => a === "folder_history").length).toBe(
      historyCallsBefore + 1,
    );
    expect(spy.mock.calls.filter(([a]) => a === "folder_change").length).toBe(
      changeCallsBefore + 1,
    );
    expect(restoreCalls).toBe(1);
  });

  it("整次恢复：changed_since=0 直接恢复，changed_since>0 先提醒确认，并始终使用首页 version", async () => {
    const onRestored = vi.fn().mockResolvedValue(undefined);
    const spy = vi
      .spyOn(sharedGroupApi, "sharedAction")
      .mockImplementation(async (action, body) => {
        if (action === "folder_history" && !body.before) {
          return {
            ok: true,
            result: {
              version: "ver-top",
              next: "p2",
              changes: [
                {
                  id: "c_new",
                  author: "bob",
                  agent: "user",
                  received_at: Date.now() - 5_000,
                  kind: "edit",
                  files: [{ path: "a.ts", change: "changed", latest: true }],
                  file_count: 1,
                  changed_since: 0,
                },
              ],
            },
          };
        }
        if (action === "folder_history" && body.before === "p2") {
          return {
            ok: true,
            result: {
              version: "ver-page2",
              next: null,
              changes: [
                {
                  id: "c_older",
                  author: "me",
                  agent: "codex-1",
                  received_at: Date.now() - 60_000,
                  kind: "edit",
                  files: [
                    { path: "b.ts", change: "changed", latest: false },
                    { path: "c.ts", change: "added", latest: false },
                  ],
                  file_count: 2,
                  changed_since: 2,
                },
              ],
            },
          };
        }
        if (action === "folder_restore") {
          return { ok: true, result: { files: body.id === "c_new" ? 1 : 2 } };
        }
        return { ok: false, error: { code: "unexpected", message: "unexpected" } };
      });

    renderSection(onRestored);
    await act(async () => {
      findButtonByText(layout.folder.history.title)!.click();
    });
    await act(async () => {
      findButtonByText(layout.folder.history.loadMore)!.click();
    });

    // 第一条单文件显示「退回」，changed_since=0 直接一键恢复无需确认
    const singleRestoreBtn = [...host.querySelectorAll("button")].find(
      (btn) => btn.textContent?.trim() === layout.folder.history.restoreEntryOne,
    );
    expect(singleRestoreBtn).toBeTruthy();
    await act(async () => {
      singleRestoreBtn!.click();
    });
    expect(spy).toHaveBeenCalledWith("folder_restore", {
      group_id: "g_test",
      id: "c_new",
      now: "ver-top",
    });

    // 重新翻到第二页测试多文件显示「退回全部」，changed_since=2 先提醒再确认，并沿用首页 version
    await act(async () => {
      findButtonByText(layout.folder.history.loadMore)!.click();
    });
    const multiRestoreBtn = [...host.querySelectorAll("button")].find(
      (btn) => btn.textContent?.trim() === layout.folder.history.restoreEntryAll,
    );
    expect(multiRestoreBtn).toBeTruthy();
    await act(async () => {
      multiRestoreBtn!.click();
    });
    expect(host.textContent).toContain("其中 2 个文件之后又被改过");

    await act(async () => {
      findButtonByText(layout.folder.history.confirmRestore)!.click();
    });
    expect(spy).toHaveBeenCalledWith("folder_restore", {
      group_id: "g_test",
      id: "c_older",
      now: "ver-top",
    });
    expect(onRestored).toHaveBeenCalledTimes(2);
  });

  it("合并另一版是删除且 diff 为空时给出说明，并支持按 Escape 取消原位确认", async () => {
    vi.spyOn(sharedGroupApi, "sharedAction").mockImplementation(async (action) => {
      if (action === "folder_history") {
        return {
          ok: true,
          result: {
            version: "v3",
            next: null,
            changes: [
              {
                id: "c_del",
                author: "me",
                agent: "codex-1",
                received_at: Date.now() - 30_000,
                kind: "merge",
                files: [{ path: "legacy.ts", change: "changed", latest: false }],
                file_count: 1,
                changed_since: 1,
              },
            ],
          },
        };
      }
      if (action === "folder_change") {
        return {
          ok: true,
          result: {
            path: "legacy.ts",
            change: "changed",
            diff: "--- a/legacy.ts\n+++ b/legacy.ts\n@@ -1 +1 @@\n-a\n+b",
            truncated: false,
            now: "blob-3",
            latest: false,
            other: { author: "bob", agent: "user", deleted: true, diff: null, truncated: false },
          },
        };
      }
      return { ok: false, error: { code: "unexpected", message: "unexpected" } };
    });

    renderSection();
    await act(async () => {
      findButtonByText(layout.folder.history.title)!.click();
    });
    await act(async () => {
      findButtonByText("legacy.ts")!.click();
    });
    await act(async () => {
      findButtonByText("Bob 的版本")!.click();
    });

    expect(host.textContent).toContain("Bob 的版本删除了这个文件。");
    const deleteOtherBtn = findButtonByText("按 Bob 的版本删除");
    expect(deleteOtherBtn).toBeTruthy();

    await act(async () => {
      deleteOtherBtn!.click();
    });
    expect(host.textContent).toContain(layout.folder.history.confirmNotLatest);

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(host.textContent).not.toContain(layout.folder.history.confirmNotLatest);
  });

  it("大批量文件记录默认只展示前 5 个，按需展开与收起", async () => {
    const manyFiles = Array.from({ length: 20 }, (_, index) => ({
      path: `src/part${index}.ts`,
      change: "added" as const,
      latest: true,
    }));
    vi.spyOn(sharedGroupApi, "sharedAction").mockImplementation(async (action) => {
      if (action === "folder_history") {
        return {
          ok: true,
          result: {
            version: "v1",
            next: null,
            changes: [
              {
                id: "c_import",
                author: "me",
                agent: "user",
                received_at: Date.now() - 180_000,
                kind: "edit",
                files: manyFiles,
                file_count: 130,
                changed_since: 0,
              },
            ],
          },
        };
      }
      return { ok: false, error: { code: "unexpected", message: "unexpected" } };
    });

    renderSection();
    await act(async () => {
      findButtonByText(layout.folder.history.title)!.click();
    });

    // 默认只展示前 5 个文件，不把 20 行全铺开霸屏
    expect(host.textContent).toContain("src/part0.ts");
    expect(host.textContent).toContain("src/part4.ts");
    expect(host.textContent).not.toContain("src/part5.ts");
    expect(host.textContent).toContain("展开更多文件（共 130 个）");

    // 点击展开后显示全部 20 个及未列出剩余数
    await act(async () => {
      findButtonByText("展开更多文件（共 130 个）")!.click();
    });
    expect(host.textContent).toContain("src/part19.ts");
    expect(host.textContent).toContain("还有 110 个文件未列出");

    // 点击收起回到前 5 个
    await act(async () => {
      findButtonByText(layout.folder.history.collapseFiles)!.click();
    });
    expect(host.textContent).not.toContain("src/part5.ts");
  });
});
