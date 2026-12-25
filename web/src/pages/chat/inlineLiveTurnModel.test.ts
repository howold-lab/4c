import { describe, expect, it } from "vitest";
import type { Actor, LedgerEvent } from "../../types";
import type { LiveWorkCard } from "./liveWorkCards";
import { buildInlineLiveTurnModel, formatElapsedSeconds } from "./inlineLiveTurnModel";

function makeActor(overrides: Partial<Actor> & { id: string }): Actor {
  return {
    id: overrides.id,
    title: overrides.title ?? overrides.id,
    role: overrides.role ?? "peer",
    runtime: overrides.runtime ?? "antigravity",
    runtime_mode: overrides.runtime_mode ?? "acp",
    runner: overrides.runner ?? "headless",
    running: overrides.running ?? true,
    enabled: overrides.enabled ?? true,
    effective_working_state: overrides.effective_working_state ?? "working",
    ...overrides,
  };
}

describe("inlineLiveTurnModel", () => {
  it("projects structured live work cards into collapsible tools, active step, and narrative", () => {
    const actor = makeActor({ id: "foreman", title: "主控专家", role: "foreman" });
    const card: LiveWorkCard = {
      actorId: "foreman",
      actorLabel: "主控专家",
      runtime: "antigravity",
      phase: "streaming",
      streamPhase: "commentary",
      text: "正在汇总最新数据并整理框架",
      transcriptBlocks: [],
      activities: [
        {
          id: "a1",
          kind: "tool",
          status: "completed",
          summary: "读取 2026复盘-初稿.docx",
          file_paths: ["docs/2026复盘-初稿.docx"],
          ts: "2026-12-24T08:00:02Z",
        },
        {
          id: "a2",
          kind: "tool",
          status: "started",
          summary: "正在写入第 2 节",
          ts: "2026-12-24T08:00:06Z",
        },
      ],
      updatedAt: "2026-12-24T08:00:06Z",
      streamId: "s1",
      pendingEventId: "p1",
    };

    const model = buildInlineLiveTurnModel({
      actors: [actor],
      liveWorkCards: [card],
      messages: [
        {
          id: "u1",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T08:00:00Z",
          data: { text: "帮我修订年度复盘" },
        },
      ],
    });

    expect(model.activeCount).toBe(1);
    expect(model.turns[0].mode).toBe("structured");
    expect(model.turns[0].completedTools).toHaveLength(1);
    expect(model.turns[0].activeTool?.summary).toBe("正在写入第 2 节");
    expect(model.turns[0].narrativeBlocks[0].text).toContain("正在汇总最新数据");
    expect(model.turns[0].canCancel).toBe(true);
  });

  it("projects PTY running actors into fallback progress rows with zero silent black box", () => {
    const ptyActor = makeActor({
      id: "pty-dev",
      title: "终端开发",
      runtime: "codex",
      runtime_mode: "default",
      runner: "pty",
      effective_working_state: "working",
      effective_working_updated_at: "2026-12-24T08:00:05Z",
    });

    const model = buildInlineLiveTurnModel({
      actors: [ptyActor],
      liveWorkCards: [],
      messages: [],
    });

    expect(model.activeCount).toBe(1);
    expect(model.turns[0].mode).toBe("pty");
    expect(model.turns[0].needsTerminalFallback).toBe(true);
    expect(model.turns[0].canCancel).toBe(false);
  });

  it("folds same-turn peer delegations and marks completion in place", () => {
    const foreman = makeActor({ id: "lead", title: "主控", role: "foreman" });
    const dataPeer = makeActor({ id: "data", title: "数据助理", role: "peer" });
    const card: LiveWorkCard = {
      actorId: "lead",
      actorLabel: "主控",
      runtime: "antigravity",
      phase: "streaming",
      streamPhase: "commentary",
      text: "等待子成员结果",
      transcriptBlocks: [],
      activities: [],
      updatedAt: "2026-12-24T08:00:10Z",
      streamId: "s1",
      pendingEventId: "p1",
    };
    const messages: LedgerEvent[] = [
      {
        id: "u1",
        kind: "chat.message",
        by: "user",
        ts: "2026-12-24T08:00:00Z",
        data: { text: "核对 12 月数据" },
      },
      {
        id: "d1",
        kind: "chat.message",
        by: "lead",
        ts: "2026-12-24T08:00:03Z",
        data: { text: "请拉取 12 月自动接待占比", to: ["data"] },
      },
      {
        id: "d2",
        kind: "chat.message",
        by: "data",
        ts: "2026-12-24T08:00:08Z",
        data: { text: "12 月自动接待占比 98.7%，首次响应 16 秒", to: ["lead"] },
      },
    ];

    const model = buildInlineLiveTurnModel({
      actors: [foreman, dataPeer],
      liveWorkCards: [card],
      messages,
    });

    expect(model.delegations).toHaveLength(1);
    expect(model.delegations[0].actorLabel).toBe("数据助理");
    expect(model.delegations[0].status).toBe("completed");
    expect(model.delegations[0].summary).toContain("98.7%");
  });

  it("formats elapsed seconds cleanly", () => {
    const start = Date.parse("2026-12-24T08:00:00Z");
    expect(formatElapsedSeconds(start, start + 12_000)).toBe("12s");
    expect(formatElapsedSeconds(start, start + 75_000)).toBe("1m 15s");
  });

  it("drops previous-turn preview sessions and suppresses internal MCP housekeeping chatter", () => {
    const actor = makeActor({
      id: "antigravity-1",
      title: "antigravity-1",
      role: "foreman",
      effective_working_state: "working",
      effective_working_updated_at: "2026-12-24T08:41:01Z",
    });
    const card: LiveWorkCard = {
      actorId: "antigravity-1",
      actorLabel: "antigravity-1",
      runtime: "antigravity",
      phase: "streaming",
      streamPhase: "final_answer",
      text: "已回复用户消息 `d20b6ab2c3ca4cd9bec8f10372d57939`（回复事件 `ed594e29490ca03504d2aed147ab`），告知当前工作目录为...",
      transcriptBlocks: [],
      activities: [],
      previewSessions: [
        {
          actorId: "antigravity-1",
          pendingEventId: "d20b6ab2c3ca4cd9bec8f10372d57939",
          currentStreamId: "s-prev",
          phase: "completed",
          streamPhase: "final_answer",
          updatedAt: "2026-12-24T08:40:15Z",
          latestText:
            "已回复用户消息 `d20b6ab2c3ca4cd9bec8f10372d57939`（回复事件 `ed594e29490ca03504d2aed147ab`），告知当前工作目录为...",
          transcriptBlocks: [
            {
              id: "b-prev",
              streamId: "s-prev",
              streamPhase: "final_answer",
              text: "已回复用户消息 `d20b6ab2c3ca4cd9bec8f10372d57939`（回复事件 `ed594e29490ca03504d2aed147ab`）",
              updatedAt: "2026-12-24T08:40:15Z",
              completed: true,
              transient: false,
            },
          ],
          activities: [],
        },
      ],
      updatedAt: "2026-12-24T08:40:15Z",
      streamId: "s-prev",
      pendingEventId: "d20b6ab2c3ca4cd9bec8f10372d57939",
    };

    // New user message arrives at 08:41:00Z, actor has not replied yet -> should NOT leak 08:40 text
    const activeModel = buildInlineLiveTurnModel({
      actors: [actor],
      liveWorkCards: [card],
      messages: [
        {
          id: "d20b6ab2c3ca4cd9bec8f10372d57939",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T08:40:00Z",
          data: { text: "你是在那个目录下处理的" },
        },
        {
          id: "u2",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T08:41:00Z",
          data: { text: "你好" },
        },
      ],
    });
    expect(activeModel.activeCount).toBe(1);
    expect(activeModel.turns[0].narrativeBlocks).toHaveLength(0);
    expect(activeModel.turns[0].statusLine).toBe("");

    // Once actor sends finalized chat.message reply to u2, live turn settles immediately
    const settledModel = buildInlineLiveTurnModel({
      actors: [actor],
      liveWorkCards: [card],
      messages: [
        {
          id: "u2",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T08:41:00Z",
          data: { text: "你好" },
        },
        {
          id: "r2",
          kind: "chat.message",
          by: "antigravity-1",
          ts: "2026-12-24T08:41:03Z",
          data: { text: "你好！我在，随时可以开始处理。", reply_to: "u2", to: ["user"] },
        },
      ],
    });
    expect(settledModel.activeCount).toBe(0);
    expect(settledModel.turns).toHaveLength(0);
    expect(settledModel.settledActorIds.has("antigravity-1")).toBe(true);
    expect(settledModel.activeActorIds.size).toBe(0);
  });

  it("shows 0ms optimistic thinking state right after user sends a message before daemon reports working", () => {
    const idleActor = makeActor({
      id: "antigravity-1",
      title: "antigravity-1",
      role: "foreman",
      running: true,
      effective_working_state: "idle",
    });
    const sentAt = Date.parse("2026-12-24T08:55:00Z");

    // 1 second after send -> immediate thinking state with zero blank gap
    const immediate = buildInlineLiveTurnModel({
      actors: [idleActor],
      liveWorkCards: [],
      messages: [
        {
          id: "u-now",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T08:55:00Z",
          data: { text: "测试一下", to: ["@foreman"] },
        },
      ],
      nowMs: sentAt + 1000,
    });
    expect(immediate.activeCount).toBe(1);
    expect(immediate.activeActorIds.has("antigravity-1")).toBe(true);
    expect(immediate.turns[0].phase).toBe("thinking");
    expect(immediate.turns[0].statusKey).toBe("thinking");

    // After 61s with no response -> auto-clears so it never hangs forever
    const expired = buildInlineLiveTurnModel({
      actors: [idleActor],
      liveWorkCards: [],
      messages: [
        {
          id: "u-now",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T08:55:00Z",
          data: { text: "测试一下", to: ["@foreman"] },
        },
      ],
      nowMs: sentAt + 61_000,
    });
    expect(expired.activeCount).toBe(0);

    // Explicitly stopped by user -> immediately clears optimistic thinking without waiting 60s
    const stopped = buildInlineLiveTurnModel({
      actors: [idleActor],
      liveWorkCards: [],
      messages: [
        {
          id: "u-now",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T08:55:00Z",
          data: { text: "测试一下", to: ["@foreman"] },
        },
      ],
      nowMs: sentAt + 2_000,
      stoppedUserMessageId: "u-now",
    });
    expect(stopped.activeCount).toBe(0);
    expect(stopped.activeActorIds.size).toBe(0);
  });

  it("extracts native ACP plan checklist steps and thinking stream cleanly", () => {
    const actor = makeActor({
      id: "plugin-1",
      title: "ACP Demo",
      runtime: "acp_plugin",
      running: true,
      effective_working_state: "working",
    });
    const card: LiveWorkCard = {
      actorId: "plugin-1",
      actorLabel: "ACP Demo",
      runtime: "acp_plugin",
      phase: "streaming",
      streamPhase: "thinking",
      text: "先读取文件再总结",
      transcriptBlocks: [
        {
          id: "t1",
          streamId: "g:turn-1:thinking",
          streamPhase: "thinking",
          text: "先读取文件再总结",
          updatedAt: "2026-12-24T11:20:01Z",
          completed: false,
          transient: true,
        },
      ],
      activities: [
        {
          id: "turn-1:plan",
          kind: "plan",
          status: "updated",
          summary: "Plan (1/3): 分析需求",
          ts: "2026-12-24T11:20:02Z",
          plan_entries: [
            { content: "读取代码", status: "completed" },
            { content: "分析需求", status: "in_progress" },
            { content: "生成结论", status: "pending" },
          ],
        },
      ],
      updatedAt: "2026-12-24T11:20:02Z",
      streamId: "g:turn-1",
      pendingEventId: "u-plan",
    };

    const model = buildInlineLiveTurnModel({
      actors: [actor],
      liveWorkCards: [card],
      messages: [
        {
          id: "u-plan",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T11:20:00Z",
          data: { text: "帮我分析" },
        },
      ],
    });
    expect(model.activeCount).toBe(1);
    expect(model.turns[0].thoughtText).toBe("先读取文件再总结");
    expect(model.turns[0].planSteps).toEqual([
      { content: "读取代码", status: "completed" },
      { content: "分析需求", status: "in_progress" },
      { content: "生成结论", status: "pending" },
    ]);
    expect(model.turns[0].statusLine).toBe("分析需求");
  });

  it("folds pre-tool commentary into completed steps and marks idle finalized actors as settled", () => {
    const actor: Actor = {
      id: "agy-1",
      title: "Antigravity",
      runtime: "antigravity",
      runner: "headless",
      runner_effective: "headless",
      runtime_mode: "acp",
      running: true,
      effective_working_state: "working",
    };
    const streamingCard: LiveWorkCard = {
      actorId: "agy-1",
      actorLabel: "Antigravity",
      runtime: "antigravity",
      phase: "streaming",
      text: "",
      transcriptBlocks: [
        {
          id: "b1",
          streamId: "g:t1",
          streamPhase: "",
          text: "我先查一下日志。",
          updatedAt: "2026-12-24T12:00:01Z",
          completed: true,
          transient: false,
        },
        {
          id: "b2",
          streamId: "g:t1",
          streamPhase: "",
          text: "查清楚了，根因是端口冲突。",
          updatedAt: "2026-12-24T12:00:04Z",
          completed: false,
          transient: false,
        },
      ],
      previewSessions: [
        {
          actorId: "agy-1",
          pendingEventId: "u-final",
          currentStreamId: "g:t1",
          phase: "streaming",
          streamPhase: "",
          updatedAt: "2026-12-24T12:00:04Z",
          latestText: "查清楚了，根因是端口冲突。",
          transcriptBlocks: [
            {
              id: "b1",
              streamId: "g:t1",
              streamPhase: "",
              text: "我先查一下日志。",
              updatedAt: "2026-12-24T12:00:01Z",
              completed: true,
              transient: false,
            },
            {
              id: "b2",
              streamId: "g:t1",
              streamPhase: "",
              text: "查清楚了，根因是端口冲突。",
              updatedAt: "2026-12-24T12:00:04Z",
              completed: false,
              transient: false,
            },
          ],
          activities: [
            {
              id: "t1:tool1",
              kind: "tool",
              status: "completed",
              summary: "Read server.log",
              ts: "2026-12-24T12:00:02Z",
            },
          ],
        },
      ],
      activities: [],
      updatedAt: "2026-12-24T12:00:04Z",
      streamId: "g:t1",
      pendingEventId: "u-final",
    };

    const liveModel = buildInlineLiveTurnModel({
      actors: [actor],
      liveWorkCards: [streamingCard],
      messages: [
        {
          id: "u-final",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T12:00:00Z",
          data: { text: "帮我查" },
        },
      ],
    });
    expect(liveModel.turns[0].narrativeBlocks.map((b) => b.text)).toEqual([
      "查清楚了，根因是端口冲突。",
    ]);
    expect(liveModel.turns[0].completedTools.map((s) => s.summary)).toContain("我先查一下日志。");

    // Once the reply lands and actor transitions to idle, settledActorIds still records agy-1
    // so RuntimeDockTicker evicts stale 6s hold entries immediately.
    const idleModel = buildInlineLiveTurnModel({
      actors: [{ ...actor, effective_working_state: "idle" }],
      liveWorkCards: [{ ...streamingCard, phase: "completed" }],
      messages: [
        {
          id: "u-final",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-24T12:00:00Z",
          data: { text: "帮我查" },
        },
        {
          id: "r-final",
          kind: "chat.message",
          by: "agy-1",
          ts: "2026-12-24T12:00:05Z",
          data: { text: "查清楚了，根因是端口冲突。", to: ["user"], reply_to: "u-final" },
        },
      ],
    });
    expect(idleModel.activeCount).toBe(0);
    expect(idleModel.settledActorIds.has("agy-1")).toBe(true);
  });
});
