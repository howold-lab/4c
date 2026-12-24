// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import type { SecretaryTaskSummary } from "../../../types";
const mocks = vi.hoisted(() => ({
  fetch: vi.fn(),
  cancel: vi.fn(),
  retry: vi.fn(),
  resubmit: vi.fn(),
  discard: vi.fn(),
  candidate: vi.fn(),
  forward: vi.fn(),
  terminal: vi.fn(),
  runtime: vi.fn(),
  t: (key: string, values?: { scope?: string }) =>
    values?.scope ? `${key}: ${values.scope}` : key,
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));
vi.mock("../../../services/api", () => ({
  fetchSecretaryTasks: mocks.fetch,
  fetchSecretaryRuntime: mocks.runtime,
  cancelSecretaryTask: mocks.cancel,
  retrySecretaryTask: mocks.retry,
  resubmitSecretaryTasks: mocks.resubmit,
  discardSecretaryTasks: mocks.discard,
  fetchSecretaryCandidate: mocks.candidate,
  forwardSecretaryProposal: mocks.forward,
  getSecretaryTerminalWebSocketUrl: () => "ws://fixture/terminal",
}));
vi.mock("../../../features/voice/NativeSessionTerminal", () => ({
  NativeSessionTerminal: (props: { generation: string; readOnly?: boolean }) => {
    mocks.terminal(props);
    return <div data-native-fixture={props.generation} />;
  },
}));
vi.mock("../../../components/LazyMarkdownRenderer", () => ({
  LazyMarkdownRenderer: ({ content }: { content: string }) => <p>{content}</p>,
}));
import { secretaryTaskOutcome } from "./secretaryTaskPresentation";
import { SecretaryTasks } from "./SecretaryTasks";
import { useUIStore } from "../../../stores/useUIStore";
const task: SecretaryTaskSummary = {
  task_id: "a-task",
  target: {
    group_id: "A",
    scope_key: "scope-a",
    kind: "ask",
    document_path: "",
    request_id: "request-a",
  },
  phase: "queued",
  cleanup_confirmed: true,
  created_at: "2026-10-10T01:00:00Z",
  updated_at: "2026-10-10T01:00:00Z",
  source_count: 1,
  preview: "A input",
  diagnostic: "",
  projection_error: "",
  previous_task_id: "",
  superseded_by: "",
  candidate_available: false,
};
const response = (tasks: SecretaryTaskSummary[]) => ({
  ok: true,
  result: { tasks, configured: true, ready: true, readiness_code: null, readiness_error: null },
});
describe("Group-owned secretary task controls", () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;
  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    vi.useFakeTimers();
    useUIStore.setState({ canAccessGlobalSettings: true });
    for (const mock of [
      mocks.fetch,
      mocks.cancel,
      mocks.retry,
      mocks.candidate,
      mocks.forward,
      mocks.terminal,
    ])
      mock.mockReset();
    mocks.fetch.mockResolvedValue(response([task]));
    mocks.runtime.mockResolvedValue({ ok: true, result: { phase: "not_started" } });
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    vi.useRealTimers();
  });
  const render = (groupId = "A", active = true) =>
    act(async () =>
      root.render(<SecretaryTasks groupId={groupId} active={active} isDark={false} />),
    );
  const button = (label: string) =>
    Array.from(host.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => b.textContent === label,
    )!;
  it("does not hide a later failed read when the workspace banner owns readiness feedback", async () => {
    mocks.fetch.mockResolvedValue({
      ok: true,
      result: {
        tasks: [],
        configured: true,
        ready: false,
        readiness_code: "owner_unavailable",
        readiness_error: "Known readiness failure",
      },
    });
    await act(async () =>
      root.render(<SecretaryTasks groupId="A" active isDark={false} hideReadinessError />),
    );
    expect(host.textContent).not.toContain("Known readiness failure");
    mocks.fetch.mockResolvedValue({ ok: false, error: { message: "Later network read failure" } });
    await act(async () => vi.advanceTimersByTime(2000));
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("Later network read failure");
  });
  it("preserves the runtime view's independent GET failure", async () => {
    const readiness = {
      configured: true,
      ready: false,
      readiness_code: "owner_unavailable",
      readiness_error: "Known owner startup reason",
    };
    mocks.fetch.mockResolvedValue({ ok: true, result: { ...readiness, tasks: [] } });
    mocks.runtime.mockResolvedValue({ ok: true, result: { ...readiness, phase: "unavailable" } });
    await act(async () =>
      root.render(<SecretaryTasks groupId="A" active isDark={false} workspace />),
    );
    mocks.runtime.mockResolvedValue({
      ok: false,
      error: { message: "Independent runtime GET failure" },
    });
    await act(async () => vi.advanceTimersByTime(2000));
    expect(host.querySelector('[data-secretary-runtime] [role="alert"]')?.textContent).toBe(
      "Independent runtime GET failure",
    );
  });
  it("retains readiness on a selected task and always exposes failed task actions", async () => {
    const diagnostic = "Owner startup failure with accepted task";
    mocks.fetch.mockResolvedValue({
      ok: true,
      result: {
        tasks: [task],
        configured: true,
        ready: false,
        readiness_code: "owner_unavailable",
        readiness_error: diagnostic,
      },
    });
    await act(async () =>
      root.render(
        <SecretaryTasks groupId="A" active isDark={false} workspace initialTaskId="a-task" />,
      ),
    );
    expect(host.textContent).toContain(diagnostic);
    expect(host.querySelector("[data-secretary-runtime]")).toBeNull();
    mocks.cancel.mockResolvedValue({ ok: false, error: { message: "Task cancellation failed" } });
    await act(async () => button("voiceSettings.cancelTask").click());
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("Task cancellation failed");
  });
  it("opens the native task view only in the explicit workspace and drops it on Group navigation", async () => {
    const running = {
      ...task,
      phase: "running" as const,
      cleanup_confirmed: false,
      execution: {
        generation: "A-generation",
        runtime: "grok",
        native_terminal: true,
        progress: "",
      },
    };
    mocks.fetch.mockResolvedValue(response([running]));
    await render();
    expect(mocks.terminal).not.toHaveBeenCalled();
    await act(async () =>
      root.render(
        <SecretaryTasks groupId="A" active isDark={false} workspace initialTaskId="a-task" />,
      ),
    );
    expect(host.querySelector('[data-native-fixture="A-generation"]')).not.toBeNull();
    expect(mocks.terminal.mock.lastCall?.[0].readOnly).toBeFalsy();
    expect(mocks.terminal.mock.lastCall?.[0].scopeId).toBe("voice-secretary");
    mocks.fetch.mockResolvedValue(response([]));
    await act(async () =>
      root.render(<SecretaryTasks groupId="B" active isDark={false} workspace />),
    );
    expect(host.querySelector("[data-native-fixture]")).toBeNull();
    expect(host.textContent).not.toContain("A input");
    expect(mocks.cancel).not.toHaveBeenCalled();
  });
  it("shows ACP progress and keeps cancellation bound to the viewed task", async () => {
    mocks.fetch.mockResolvedValue(
      response([
        {
          ...task,
          phase: "running",
          cleanup_confirmed: false,
          execution: {
            generation: "ACP-A",
            runtime: "copilot",
            native_terminal: false,
            progress: "Checking the requested file.",
          },
        },
      ]),
    );
    await act(async () =>
      root.render(
        <SecretaryTasks groupId="A" active isDark={false} workspace initialTaskId="a-task" />,
      ),
    );
    expect(host.querySelector("[data-native-fixture]")).toBeNull();
    expect(host.textContent).toContain("Checking the requested file.");
    expect(host.textContent).toContain("scope-a");
    expect(host.querySelector("[data-secretary-tasks] ul")).toBeNull();
    expect(host.querySelector("[data-secretary-stage] details")?.hasAttribute("open")).toBe(false);
    mocks.cancel.mockResolvedValue({ ok: true, result: { cancel_requested: true } });
    mocks.fetch.mockResolvedValue(response([{ ...task, phase: "cancelled" }]));
    await act(async () => button("voiceSettings.cancelTask").click());
    expect(mocks.cancel).toHaveBeenCalledWith("A", "a-task");
    expect(host.textContent).toContain("voiceSettings.phases.cancelled");
    expect(mocks.retry).not.toHaveBeenCalled();
  });
  it("omits the redundant workspace header row and preserves a selected task when newer work appears", async () => {
    const older: SecretaryTaskSummary = {
      ...task,
      task_id: "older",
      phase: "done",
      preview: "Earlier question",
      created_at: "2026-10-09T01:00:00Z",
    };
    mocks.fetch.mockResolvedValue(response([task, older]));
    await act(async () =>
      root.render(<SecretaryTasks groupId="A" groupTitle="cccc" active isDark={false} workspace />),
    );
    expect(host.querySelector("h3")).toBeNull();
    expect(button("voiceSettings.recentTasks")).toBeUndefined();
    expect(host.querySelector("[data-secretary-runtime]")).not.toBeNull();
    await act(async () =>
      root.render(
        <SecretaryTasks groupId="A" active isDark={false} workspace initialTaskId="older" />,
      ),
    );
    expect(host.querySelector("[data-secretary-stage] h4")?.textContent).toBe("Earlier question");
    mocks.fetch.mockResolvedValue(response([{ ...task, task_id: "new", phase: "running" }, older]));
    await act(async () => vi.advanceTimersByTime(2000));
    expect(host.querySelector("[data-secretary-stage] h4")?.textContent).toBe("Earlier question");
    await act(async () => button("voiceSettings.resident.backToSecretary").click());
    expect(host.querySelector("[data-secretary-runtime]")).not.toBeNull();
    expect(mocks.cancel).not.toHaveBeenCalled();
  });
  it("does not apply an old action after navigating A to B to A", async () => {
    let complete!: (value: unknown) => void;
    mocks.cancel.mockImplementation(
      () =>
        new Promise((resolve) => {
          complete = resolve;
        }),
    );
    await render();
    await act(async () => button("voiceSettings.cancelTask").click());
    mocks.fetch.mockResolvedValue(response([]));
    await render("B");
    await render("A");
    await act(async () => complete({ ok: false, error: { message: "Stale cancellation error" } }));
    expect(host.textContent).not.toContain("Stale cancellation error");
    expect(host.querySelector("[data-secretary-tasks]")).toBeNull();
    expect(mocks.cancel).toHaveBeenCalledWith("A", "a-task");
  });
  it("pauses stale polling while a mutation is pending, then refreshes its result", async () => {
    let complete!: (value: unknown) => void;
    mocks.cancel.mockImplementation(
      () =>
        new Promise((resolve) => {
          complete = resolve;
        }),
    );
    await render();
    await act(async () => button("voiceSettings.cancelTask").click());
    const reads = mocks.fetch.mock.calls.length;
    await act(async () => vi.advanceTimersByTime(4000));
    expect(mocks.fetch).toHaveBeenCalledTimes(reads);
    mocks.fetch.mockResolvedValue(response([{ ...task, phase: "cancelled" }]));
    await act(async () => complete({ ok: true, result: { cancel_requested: true } }));
    expect(host.textContent).toContain("voiceSettings.phases.cancelled");
    expect(button("voiceSettings.retryTask").disabled).toBe(false);
    expect(mocks.retry).not.toHaveBeenCalled();
  });
  it("publishes slow task reads without starting overlapping polls", async () => {
    mocks.fetch.mockImplementation(
      () => new Promise((resolve) => setTimeout(() => resolve(response([task])), 2500)),
    );
    await render();
    await act(async () => vi.advanceTimersByTimeAsync(2500));
    expect(host.textContent).toContain("A input");
    expect(mocks.fetch).toHaveBeenCalledTimes(1);
    await act(async () => vi.advanceTimersByTimeAsync(4000));
    expect(mocks.fetch).toHaveBeenCalledTimes(2);
    expect(host.textContent).toContain("A input");
    expect(mocks.cancel).not.toHaveBeenCalled();
  });
  it("clears a recovered read error without suppressing later action errors", async () => {
    mocks.fetch.mockResolvedValueOnce({ ok: false, error: { message: "Temporary read failure" } });
    await render();
    expect(host.textContent).toContain("Temporary read failure");
    await act(async () => vi.advanceTimersByTime(2000));
    expect(host.textContent).not.toContain("Temporary read failure");
    expect(host.textContent).toContain("A input");
  });
  it("shows saved input waiting for configuration even before any job exists", async () => {
    mocks.fetch.mockResolvedValue({
      ok: true,
      result: {
        tasks: [],
        configured: false,
        ready: false,
        readiness_code: "not_configured",
        readiness_error: "Global Voice Secretary is not configured",
        deferred_sources: 3,
      },
    });
    await render();
    expect(host.textContent).toContain("voiceSettings.sourcesUnconfigured");
    expect(host.querySelector("[data-secretary-tasks]")).not.toBeNull();
    expect(mocks.cancel).not.toHaveBeenCalled();
  });
  it("keeps saved input waiting for an unavailable owner distinct from missing configuration", async () => {
    mocks.fetch.mockResolvedValue({
      ok: true,
      result: {
        tasks: [],
        configured: true,
        ready: false,
        readiness_code: "owner_unavailable",
        readiness_error: "Owner is unavailable",
        deferred_sources: 3,
      },
    });
    await render();
    expect(host.textContent).toContain("voiceSettings.sourcesUnavailable");
    expect(host.textContent).not.toContain("voiceSettings.sourcesUnconfigured");
    expect(mocks.retry).not.toHaveBeenCalled();
    expect(mocks.cancel).not.toHaveBeenCalled();
  });
  it("keeps document gaps and shutdown interruption visible beyond twelve records", async () => {
    mocks.fetch.mockResolvedValue({
      ok: true,
      result: {
        configured: true,
        ready: true,
        readiness_code: null,
        readiness_error: null,
        unprocessed_document_sources: 1,
        tasks: Array.from({ length: 15 }, (_, index) => ({
          ...task,
          task_id: `task-${index}`,
          preview: `Source ${index}`,
          phase: "cancelled",
          cancellation_reason: "shutdown",
          target: { ...task.target, kind: "document" },
        })),
      },
    });
    await render();
    expect(host.textContent).toContain("voiceSettings.sourcesUnprocessed");
    expect(host.textContent).toContain("voiceSettings.interrupted");
    expect(host.textContent).toContain("Source 14");
    expect(host.querySelectorAll("details")).toHaveLength(15);
  });
  it("resubmits or, after confirmation, discards unwritten document inputs", async () => {
    mocks.fetch.mockResolvedValue({
      ok: true,
      result: {
        configured: true,
        ready: true,
        readiness_code: null,
        readiness_error: null,
        unprocessed_document_sources: 3,
        tasks: [{ ...task, phase: "failed", target: { ...task.target, kind: "document" } }],
      },
    });
    mocks.resubmit.mockResolvedValue({ ok: true, result: {} });
    mocks.discard.mockResolvedValue({ ok: true, result: {} });
    await render();
    const button = (label: string) =>
      Array.from(host.querySelectorAll("button")).find((b) => b.textContent === label)!;
    await act(async () => button("voiceSettings.resubmitUnprocessed").click());
    expect(mocks.resubmit).toHaveBeenCalledWith("A");
    const confirm = vi.fn().mockReturnValueOnce(false);
    vi.stubGlobal("confirm", confirm);
    await act(async () => button("voiceSettings.discardUnprocessed").click());
    expect(mocks.discard).not.toHaveBeenCalled();
    confirm.mockReturnValueOnce(true);
    await act(async () => button("voiceSettings.discardUnprocessed").click());
    expect(mocks.discard).toHaveBeenCalledWith("A");
    vi.unstubAllGlobals();
  });
});

describe("secretary task status line", () => {
  let host: HTMLDivElement;
  let root: ReturnType<typeof createRoot>;
  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    for (const mock of [mocks.fetch, mocks.cancel, mocks.retry, mocks.terminal]) mock.mockReset();
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
  });

  it("keeps routine failures collapsed into one action row, expands only when user input is needed, and scopes by document", async () => {
    const onAttention = vi.fn();
    mocks.fetch.mockResolvedValue({
      ok: true,
      result: {
        configured: true,
        ready: true,
        readiness_code: null,
        readiness_error: null,
        unprocessed_document_sources: 5,
        tasks: [
          { ...task, task_id: "ask-task", preview: "Ask input", phase: "running" },
          {
            ...task,
            task_id: "doc-failed",
            preview: "Doc input",
            phase: "failed",
            diagnostic: "Document lock was lost",
            target: { ...task.target, kind: "document", document_path: "voice/finance.md" },
          },
          {
            ...task,
            task_id: "doc-done",
            preview: "Done input",
            phase: "done",
            target: { ...task.target, kind: "document", document_path: "voice/clean.md" },
          },
        ],
      },
    });
    const docs = [
      {
        document_id: "d1",
        document_path: "voice/finance.md",
        title: "Finance",
        content: "",
        status: "active",
      },
      {
        document_id: "d2",
        document_path: "voice/clean.md",
        title: "Clean",
        content: "",
        status: "active",
      },
    ];
    await act(async () =>
      root.render(
        <SecretaryTasks
          groupId="A"
          active
          isDark={false}
          kinds={["document"]}
          documents={docs}
          documentPath="voice/finance.md"
          onAttentionDocumentsChange={onAttention}
        />,
      ),
    );
    expect(onAttention).toHaveBeenLastCalledWith(new Set(["voice/finance.md"]));
    expect(host.textContent).toContain("voiceSettings.sourcesUnprocessed");
    expect(host.textContent).not.toContain("Ask input");
    // 普通失败默认收起，不直接摊开报错代码框与重复的「重新发起任务」按钮
    const visibleBefore = Array.from(host.querySelectorAll("details")).filter(
      (details) => !details.closest("[hidden]"),
    );
    expect(visibleBefore).toHaveLength(0);
    const toggle = host.querySelector<HTMLButtonElement>("[data-secretary-tasks-toggle]")!;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await act(async () => toggle.click());
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    const visibleAfter = Array.from(host.querySelectorAll("details")).filter(
      (details) => !details.closest("[hidden]"),
    );
    expect(visibleAfter).toHaveLength(1);
    expect(visibleAfter[0].textContent).toContain("Finance");
    expect(visibleAfter[0].textContent).not.toContain("finance.md");
    expect(visibleAfter[0].textContent).toContain("Document lock was lost");

    // 切到正常文档时，不串入其他文档的未写入提示与报错
    await act(async () =>
      root.render(
        <SecretaryTasks
          groupId="A"
          active
          isDark={false}
          kinds={["document"]}
          documents={docs}
          documentPath="voice/clean.md"
          onAttentionDocumentsChange={onAttention}
        />,
      ),
    );
    expect(host.textContent).not.toContain("voiceSettings.sourcesUnprocessed");
    expect(host.textContent).toContain("voiceSettings.taskLine.recent");
  });

  it("auto-expands inline when a document task requires user clarification", async () => {
    mocks.fetch.mockResolvedValue(
      response([
        {
          ...task,
          task_id: "doc-clarify",
          preview: "Clarify input",
          phase: "needs_user",
          target: { ...task.target, kind: "document", document_path: "notes.md" },
        },
      ]),
    );
    await act(async () =>
      root.render(<SecretaryTasks groupId="A" active isDark={false} kinds={["document"]} />),
    );
    const visible = Array.from(host.querySelectorAll("details")).filter(
      (details) => !details.closest("[hidden]"),
    );
    expect(visible).toHaveLength(1);
    expect(visible[0].open).toBe(true);
  });
});

describe("execution result delivery labels", () => {
  it("does not infer document writes or synchronized answers from completion alone", () => {
    const done = { ...task, phase: "done" as const };
    expect(secretaryTaskOutcome(done)).toBe("completed");
    expect(secretaryTaskOutcome({ ...done, projected_at: "2026-10-09T01:00:00Z" })).toBe(
      "answerReady",
    );
    const doc = { ...done, target: { ...task.target, kind: "document" as const } };
    expect(secretaryTaskOutcome(doc)).toBe("completed");
    expect(
      secretaryTaskOutcome({
        ...doc,
        receipt: { status: "done", document_version: "sha", output: {} },
      }),
    ).toBe("documentWritten");
    expect(
      secretaryTaskOutcome({ ...doc, projection_error: "Index could not be synchronized" }),
    ).toBe("syncFailed");
  });
  it("distinguishes unchanged, stale and dismissed prompt results", () => {
    const prompt = {
      ...task,
      phase: "done" as const,
      target: { ...task.target, kind: "prompt" as const },
    };
    expect(
      secretaryTaskOutcome({ ...prompt, receipt: { status: "done", output: { no_op: true } } }),
    ).toBe("noChange");
    expect(secretaryTaskOutcome({ ...prompt, prompt_draft_status: "stale" })).toBe("stale");
    expect(secretaryTaskOutcome({ ...prompt, prompt_draft_status: "dismissed" })).toBe("dismissed");
  });
});
