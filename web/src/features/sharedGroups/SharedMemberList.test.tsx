// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { createInstance } from "i18next";
import { I18nextProvider } from "react-i18next";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vite-plus/test";
import layout from "../../i18n/locales/zh/layout.json";
import { SharedMemberList } from "./SharedMemberList";
import type { SharedGroupSummary } from "./sharedGroupApi";

const i18n = createInstance();
let host: HTMLDivElement, root: Root;

beforeAll(async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  await i18n.init({
    lng: "zh",
    resources: { zh: { layout } },
    interpolation: { escapeValue: false },
  });
});
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const owner = { handle: "al", name: "Alice", owner: true, removed: false, seq: 1 };
const render = (summary: SharedGroupSummary, onRemove = vi.fn()) =>
  act(() =>
    root.render(
      <I18nextProvider i18n={i18n}>
        <SharedMemberList summary={summary} busy={false} onRemove={onRemove} />
      </I18nextProvider>,
    ),
  );

it("在每位成员下列出他带进来的 Agent，未加 Agent 的成员给出提示", () => {
  const onRemove = vi.fn();
  render(
    {
      group_id: "g",
      shared: true,
      owner: true,
      handle: "al",
      members: [
        owner,
        { handle: "bob", name: "bob", owner: false, removed: false, seq: 2 },
        { handle: "amy", name: "amy", owner: false, removed: false, seq: 3 },
      ],
      agents: [
        { id: "bob-dev", handle: "bob", title: "前端", enabled: true },
        { id: "bob-off", handle: "bob", title: "", enabled: false },
      ],
    },
    onRemove,
  );
  const items = [...host.querySelectorAll("#shared-members ~ ul > li")];
  expect(items[1].textContent).toContain("前端");
  expect(items[1].textContent).toContain("bob-dev");
  expect(items[1].textContent).not.toContain("bob-off");
  expect(items[2].textContent).toContain(layout.shared.noAgents);
  // 自己这一行不显示「暂无启用的 Agent」，也没有移出按钮。
  expect(items[0].textContent).not.toContain(layout.shared.noAgents);
  expect(items[0].querySelector("button")).toBeNull();
  expect(host.textContent).not.toContain(layout.shared.aloneHint);
  act(() => items[1].querySelector("button")!.click());
  expect(onRemove).toHaveBeenCalledWith(expect.objectContaining({ handle: "bob" }));
});

it("旧服务不返回 agents 时不显示「暂无启用的 Agent」，并显示与名字不同的 handle", () => {
  render({
    group_id: "g",
    shared: true,
    owner: true,
    handle: "al",
    members: [owner, { handle: "bob", name: "bob", owner: false, removed: false, seq: 2 }],
  });
  expect(host.textContent).not.toContain(layout.shared.noAgents);
  expect(host.textContent).toContain("user:al");
  expect(host.textContent).not.toContain("user:bob");
});

it("群主独自一人时说明对方的 Agent 如何出现", () => {
  render({ group_id: "g", shared: true, owner: true, handle: "al", members: [owner] });
  expect(host.textContent).toContain(layout.shared.aloneHint);
});
