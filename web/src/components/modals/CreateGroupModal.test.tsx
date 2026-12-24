// @vitest-environment happy-dom
import { createInstance } from "i18next";
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vite-plus/test";
import enModals from "../../i18n/locales/en/modals.json";
import enCommon from "../../i18n/locales/en/common.json";
import * as sharedGroups from "../../features/sharedGroups/sharedGroupApi";
import { useGroupStore, useUIStore } from "../../stores";
import { CreateGroupModal, type CreateGroupModalProps } from "./CreateGroupModal";

const i18n = createInstance();
let host: HTMLDivElement;
let root: Root;

beforeAll(async () => {
  await i18n
    .use(initReactI18next)
    .init({
      lng: "en",
      resources: { en: { modals: enModals, common: enCommon } },
      defaultNS: "modals",
      interpolation: { escapeValue: false },
    });
});

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
  useUIStore.setState(useUIStore.getInitialState(), true);
});

function Harness(props: Partial<CreateGroupModalProps>) {
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  return (
    <CreateGroupModal
      isOpen
      isDark={false}
      busy=""
      dirSuggestions={[]}
      dirItems={[]}
      currentDir=""
      parentDir={null}
      showDirBrowser={false}
      createGroupPath={path}
      setCreateGroupPath={setPath}
      createGroupName={name}
      setCreateGroupName={setName}
      creatingDirectory={false}
      onFetchDirContents={vi.fn()}
      onCreateDirectory={async () => false}
      onCreateGroup={vi.fn()}
      onClose={vi.fn()}
      onCancelAndReset={vi.fn()}
      {...props}
    />
  );
}

function inputs(): { path: HTMLInputElement; name: HTMLInputElement } {
  const path = document.querySelector<HTMLInputElement>(
    `input[placeholder="${enModals.createGroup.pathPlaceholder}"]`,
  );
  const name = document.querySelector<HTMLInputElement>(
    `input[placeholder="${enModals.createGroup.groupNamePlaceholder}"]`,
  );
  if (!path || !name) throw new Error("create group inputs not found");
  return { path, name };
}

async function typeInto(input: HTMLInputElement, text: string) {
  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  for (const char of text) {
    await act(async () => {
      setValue?.call(input, input.value + char);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }
}

async function replaceValue(input: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const setValue = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), "value")?.set;
  await act(async () => {
    setValue?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function mount(props: Partial<CreateGroupModalProps> = {}) {
  await act(async () =>
    root.render(
      <I18nextProvider i18n={i18n}>
        <Harness {...props} />
      </I18nextProvider>,
    ),
  );
}

function button(label: string) {
  const target = Array.from(document.querySelectorAll("button")).find(
    (item) => item.textContent === label && !item.closest("[hidden]"),
  );
  if (!target) throw new Error(`Missing button: ${label}`);
  return target;
}

it("selects Join by click and keyboard and only shows the create footer on the blank tab", async () => {
  useUIStore.setState({ isWebAdmin: true, webReadOnly: false });
  await mount({ onSelectGroup: vi.fn() });
  const blank = button(enModals.createGroup.blankStart);
  const join = button(enModals.joinShared.tab);
  const create = button(enModals.createGroup.createGroup);
  await act(async () => join.click());
  expect(join.getAttribute("aria-selected")).toBe("true");
  expect(document.getElementById(join.getAttribute("aria-controls")!)?.hidden).toBe(false);
  expect(button(enModals.joinShared.join).disabled).toBe(true);
  expect(document.querySelector("fieldset")).toBeNull();
  expect(document.body.textContent).not.toContain(enModals.createGroup.subtitle);
  expect(create.isConnected).toBe(false);
  await act(async () => blank.click());
  expect(blank.getAttribute("aria-selected")).toBe("true");
  expect(button(enModals.createGroup.createGroup)).toBeDefined();
  await act(async () => {
    blank.focus();
    blank.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
  });
  expect(join.getAttribute("aria-selected")).toBe("true");
  await act(async () => useUIStore.setState({ webReadOnly: true }));
  expect(blank.getAttribute("aria-selected")).toBe("true");
  expect(join.getAttribute("aria-disabled")).toBe("true");
  expect(document.querySelector("textarea")).toBeNull();
});

it("joins with just the folder key and refreshes the sidebar without choosing a directory", async () => {
  useUIStore.setState({
    isWebAdmin: true,
    webReadOnly: false,
    isSmallScreen: true,
    sidebarOpen: true,
  });
  const refresh = vi.spyOn(useGroupStore.getState(), "refreshGroups").mockResolvedValue();
  const onSelectGroup = vi.fn();
  const group_id = "g_joined";
  useUIStore.getState().setGroupWorkView(group_id, "terminals");
  const key = "cccc-group:test#workspace=192.168.1.5:3111";
  const action = vi
    .spyOn(sharedGroups, "sharedAction")
    .mockResolvedValue({
      ok: true,
      result: { group_id, joining: false, workspace: { path: "/work/project" } },
    });
  await mount({ onSelectGroup });
  await act(async () => button(enModals.joinShared.tab).click());
  const input = document.querySelector("textarea")!;
  await replaceValue(input, "cccc-group:test#work");
  expect(button(enModals.joinShared.join).disabled).toBe(true);
  expect(document.body.textContent).toContain(enModals.joinShared.needKey);
  await replaceValue(input, "cccc-group:any-member-can-send-the-folder");
  expect(button(enModals.joinShared.join).disabled).toBe(false);
  await replaceValue(input, key);
  const name = document.querySelector<HTMLInputElement>(
    `input[placeholder="${enModals.joinShared.yourNamePlaceholder}"]`,
  )!;
  await replaceValue(name, key);
  expect(button(enModals.joinShared.join).disabled).toBe(true);
  await replaceValue(name, "");
  await act(async () => button(enModals.joinShared.join).click());
  expect(action).toHaveBeenCalledExactlyOnceWith("join", { key, name: "" });
  expect(onSelectGroup).toHaveBeenCalledWith(group_id);
  expect(useUIStore.getState().sidebarOpen).toBe(false);
  expect(useUIStore.getState().chatSessions[group_id].workView).toBe("messages");
  expect(refresh).toHaveBeenCalledTimes(1);
});

it.each([
  { isWebAdmin: false },
  { isWebAdmin: true, webReadOnly: true },
  { isWebAdmin: true, busy: "create" },
  { isWebAdmin: true, creatingDirectory: true },
  { isWebAdmin: true, onSelectGroup: undefined },
])(
  "blocks Join without permission, a selection handler, or while creating: %o",
  async ({ isWebAdmin, webReadOnly = false, ...props }) => {
    useUIStore.setState({ isWebAdmin, webReadOnly });
    await mount({ onSelectGroup: vi.fn(), ...props });
    const join = button(enModals.joinShared.tab);
    expect(join.getAttribute("aria-disabled")).toBe("true");
    await act(async () => join.click());
    expect(button(enModals.createGroup.blankStart).getAttribute("aria-selected")).toBe("true");
    expect(document.querySelector("textarea")).toBeNull();
  },
);

it("keeps a group name the user typed when the path changes", async () => {
  await mount();
  await typeInto(inputs().path, "/tmp/demo");
  await replaceValue(inputs().name, "My team");
  await typeInto(inputs().path, "_two");
  expect(inputs().path.value).toBe("/tmp/demo_two");
  expect(inputs().name.value).toBe("My team");
});

it("retries a failed project download without submitting a second join", async () => {
  useUIStore.setState({
    isWebAdmin: true,
    webReadOnly: false,
    isSmallScreen: true,
    sidebarOpen: true,
  });
  const group_id = "g_workspace";
  const key = "cccc-group:test#workspace=192.168.1.5:3111";
  const onSelectGroup = vi.fn();
  vi.spyOn(useGroupStore.getState(), "refreshGroups").mockResolvedValue();
  const action = vi
    .spyOn(sharedGroups, "sharedAction")
    .mockResolvedValueOnce({
      ok: true,
      result: { group_id, joining: false, workspace: { error: "offline" } },
    })
    .mockResolvedValueOnce({ ok: true, result: { path: "/work/project" } });
  await mount({ onSelectGroup });
  await act(async () => button(enModals.joinShared.tab).click());
  await replaceValue(document.querySelector("textarea")!, key);
  await act(async () => button(enModals.joinShared.join).click());
  expect(action).toHaveBeenCalledWith("join", { key, name: "" });
  expect(document.body.textContent).toContain(enModals.joinShared.downloadFailed);
  expect(onSelectGroup).not.toHaveBeenCalled();
  expect(useUIStore.getState().sidebarOpen).toBe(true);
  await act(async () => button(enCommon.retry).click());
  expect(action).toHaveBeenLastCalledWith("workspace_fetch", { group_id, branch: "main" });
  expect(onSelectGroup).toHaveBeenCalledWith(group_id);
  expect(useUIStore.getState().sidebarOpen).toBe(false);
});

it("does not switch groups when a project finishes downloading after leaving the join tab", async () => {
  useUIStore.setState({ isWebAdmin: true, webReadOnly: false });
  const onSelectGroup = vi.fn();
  let finish!: () => void;
  vi.spyOn(sharedGroups, "sharedAction").mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = () =>
          resolve({
            ok: true,
            result: {
              group_id: "g_background",
              joining: false,
              workspace: { path: "/work/project" },
            },
          });
      }),
  );
  await mount({ onSelectGroup });
  await act(async () => button(enModals.joinShared.tab).click());
  await replaceValue(
    document.querySelector("textarea")!,
    "cccc-group:test#workspace=192.168.1.5:3000",
  );
  await act(async () => button(enModals.joinShared.join).click());
  expect(document.body.textContent).toContain(enModals.joinShared.downloading);
  await act(async () => button(enModals.createGroup.blankStart).click());
  await act(async () => finish());
  expect(onSelectGroup).not.toHaveBeenCalled();
});

it("opens directly on the join tab with a join title, traps focus inside without opening the soft keyboard, and returns focus on close", async () => {
  useUIStore.setState({ isWebAdmin: true, webReadOnly: false });
  const launcher = document.createElement("button");
  launcher.textContent = "Join group chat";
  document.body.appendChild(launcher);
  launcher.focus();
  try {
    await mount({ initialTab: "join", onSelectGroup: vi.fn() });
    const heading = () => document.getElementById("create-group-title")?.textContent ?? "";
    expect(button(enModals.joinShared.tab).getAttribute("aria-selected")).toBe("true");
    expect(heading()).toContain(enModals.joinShared.tab);
    expect(heading()).not.toContain(enModals.createGroup.title);
    expect(document.querySelector("textarea")).not.toBeNull();

    const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!;
    await vi.waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    // Must not auto-focus the textarea/input so touch devices do not force the soft keyboard open.
    expect(document.activeElement?.tagName).not.toBe("TEXTAREA");
    expect(document.activeElement?.tagName).not.toBe("INPUT");

    // Closing returns focus to the launcher, and reopening with default tab restores blank + create title.
    await mount({ isOpen: false, initialTab: "blank", onSelectGroup: vi.fn() });
    await vi.waitFor(() => expect(document.activeElement).toBe(launcher));

    await mount({ isOpen: true, initialTab: "blank", onSelectGroup: vi.fn() });
    expect(button(enModals.createGroup.blankStart).getAttribute("aria-selected")).toBe("true");
    expect(heading()).toContain(enModals.createGroup.title);
  } finally {
    launcher.remove();
  }
});

it("resets via onCancelAndReset when dismissed with Escape", async () => {
  const onClose = vi.fn();
  const onCancelAndReset = vi.fn();
  await mount({ onClose, onCancelAndReset });
  await act(async () => {
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  });
  expect(onCancelAndReset).toHaveBeenCalledTimes(1);
  expect(onClose).not.toHaveBeenCalled();
});

it("keeps an unfinished join key and name when switching tabs and returning", async () => {
  useUIStore.setState({ isWebAdmin: true, webReadOnly: false });
  await mount({ onSelectGroup: vi.fn() });
  await act(async () => button(enModals.joinShared.tab).click());
  const keyInput = document.querySelector<HTMLTextAreaElement>("textarea")!;
  const nameInput = document.querySelector<HTMLInputElement>(
    `input[placeholder="${enModals.joinShared.yourNamePlaceholder}"]`,
  )!;
  await replaceValue(keyInput, "cccc-group:draft-key#workspace=192.0.2.10:3000");
  await replaceValue(nameInput, "Alice");
  await act(async () => button(enModals.createGroup.blankStart).click());
  await act(async () => button(enModals.joinShared.tab).click());
  expect(document.querySelector<HTMLTextAreaElement>("textarea")?.value).toBe(
    "cccc-group:draft-key#workspace=192.0.2.10:3000",
  );
  expect(
    document.querySelector<HTMLInputElement>(
      `input[placeholder="${enModals.joinShared.yourNamePlaceholder}"]`,
    )?.value,
  ).toBe("Alice");
});
