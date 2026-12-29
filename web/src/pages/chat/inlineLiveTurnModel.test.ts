import { describe, expect, it } from "vitest";
import type { Actor, LedgerEvent } from "../../types";
import type { LiveWorkCard } from "./liveWorkCards";
import {
  activeTurnStreams,
  buildInlineLiveTurnModel,
  filterInlineLiveTurnModelForMember,
  formatElapsedSeconds,
  stripSilentReplyMarkers,
} from "./inlineLiveTurnModel";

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
  it("keeps a running turn's steps across a queued follow-up and a progress note", () => {
    const actor = makeActor({
      id: "lead",
      role: "foreman",
      runtime: "codex",
      runtime_mode: "structured",
      effective_active_task_id: "run",
    });
    const before = "2026-12-27T10:05:00Z";
    const after = "2026-12-27T10:18:00Z";
    const activity = {
      id: "check",
      kind: "command",
      status: "completed",
      summary: "Run tests",
      ts: before,
    };
    const live = {
      actorId: actor.id,
      pendingEventId: "notice",
      currentStreamId: "generation:run",
      phase: "streaming",
      streamPhase: "",
      updatedAt: before,
      latestText: "",
      activities: [activity],
      transcriptBlocks: [],
    };
    const pending = {
      ...live,
      pendingEventId: "follow-up",
      currentStreamId: "pending:follow-up",
      phase: "pending",
      updatedAt: after,
      activities: [{ ...activity, kind: "queued", status: "queued", summary: "Queued" }],
    };
    const card: LiveWorkCard = {
      ...pending,
      actorLabel: actor.id,
      runtime: "codex",
      phase: "pending",
      text: "",
      streamId: pending.currentStreamId,
      previewSessions: [live, pending],
    };
    const messages: LedgerEvent[] = [
      {
        id: "follow-up",
        kind: "chat.message",
        by: "user",
        ts: after,
        data: { text: "进度如何", to: ["lead"] },
      },
    ];
    const view = () =>
      buildInlineLiveTurnModel({ actors: [actor], liveWorkCards: [card], messages });
    const initial = view().turns[0];
    expect(initial.completedTools).toHaveLength(1);
    expect(initial.turnEventId).toBe("notice");
    expect(initial.cancelTarget).toEqual({ generation: "generation", turnId: "run" });
    live.currentStreamId = "generation:run:thinking";
    expect(view().turns[0].cancelTarget).toEqual(initial.cancelTarget);
    messages.push({
      id: "note",
      kind: "chat.message",
      by: "lead",
      ts: "2026-12-27T10:19:00Z",
      data: { text: "正在验证", to: ["user"] },
    });
    expect(view().turns[0]?.completedTools[0]?.summary).toBe("tests");
    live.activities.push({ ...activity, id: "next", summary: "Verify", ts: after });
    expect(view().turns[0]?.startedAtMs).toBe(Date.parse(before));
    actor.effective_active_task_id = "different";
    expect(view().turns).toHaveLength(0);
    actor.effective_active_task_id = "run";
    live.phase = "completed";
    expect(view().turns).toHaveLength(0);
  });

  it("binds a waiting row to the announced turn, never to a pending message or a previous run", () => {
    const actors = [makeActor({ id: "lead", effective_active_task_id: "turn:2" })];
    const activeStreams = activeTurnStreams(actors, {
      lead: [
        { type: "headless.turn.started", data: { turn_id: "turn:2", stream_id: "gen:turn:2" } },
        { type: "headless.turn.completed", data: { turn_id: "turn:1", stream_id: "gen:turn:1" } },
      ],
    });
    const view = () =>
      buildInlineLiveTurnModel({ actors, activeStreams, liveWorkCards: [], messages: [] }).turns[0];
    expect(view().cancelTarget).toEqual({ generation: "gen", turnId: "turn:2" });
    actors[0].effective_active_task_id = "turn:3";
    expect(view().cancelTarget).toBeUndefined();
    activeStreams.lead = "pending:turn:3";
    expect(view().cancelTarget).toBeUndefined();
  });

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

    const model = buildInlineLiveTurnModel({ actors: [ptyActor], liveWorkCards: [], messages: [] });

    expect(model.activeCount).toBe(1);
    expect(model.turns[0].mode).toBe("pty");
    expect(model.turns[0].needsTerminalFallback).toBe(true);
    expect(model.turns[0].canCancel).toBe(false);
    expect(model.turns[0].statusLine).toBe("");

    // 过滤内部机器枚举（pty_running_state_unknown），保留可读人类进展摘要。
    const internalReasonModel = buildInlineLiveTurnModel({
      actors: [
        makeActor({
          id: "pty-dev",
          runtime: "codex",
          runtime_mode: "default",
          runner: "pty",
          effective_working_state: "working",
          effective_working_reason: "pty_running_state_unknown",
        }),
      ],
      liveWorkCards: [],
      messages: [],
    });
    expect(internalReasonModel.turns[0].statusLine).toBe("");

    const humanReasonModel = buildInlineLiveTurnModel({
      actors: [
        makeActor({
          id: "pty-dev",
          runtime: "codex",
          runtime_mode: "default",
          runner: "pty",
          effective_working_state: "working",
          effective_working_reason: "正在运行单元测试并检查日志",
        }),
      ],
      liveWorkCards: [],
      messages: [],
    });
    expect(humanReasonModel.turns[0].statusLine).toBe("正在运行单元测试并检查日志");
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

  it("hides silent-turn markers, even half streamed, but keeps a mention in a sentence", () => {
    expect(stripSilentReplyMarkers("[NO_REPLY]\n[NO_REPLY]\n\n`[no_reply]`")).toBe("");
    expect(stripSilentReplyMarkers("[NO_REPLY]\n[NO_RE")).toBe("");
    expect(stripSilentReplyMarkers("[NO_REPLY][NO_REPLY]Done")).toBe("Done");
    expect(stripSilentReplyMarkers("Done\n[NO_REPLY]")).toBe("Done");
    expect(stripSilentReplyMarkers("Print [NO_REPLY] to stay quiet")).toBe(
      "Print [NO_REPLY] to stay quiet",
    );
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

    // After 13s with no daemon working signal -> auto-clears instead of spinning for a full minute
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
      nowMs: sentAt + 13_000,
    });
    expect(expired.activeCount).toBe(0);

    // Stopped/paused Group or stopped Actor -> never shows fake optimistic thinking
    const pausedGroup = buildInlineLiveTurnModel({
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
      groupRunning: false,
    });
    expect(pausedGroup.activeCount).toBe(0);

    const stoppedActor = buildInlineLiveTurnModel({
      actors: [{ ...idleActor, running: false, effective_working_state: "stopped" }],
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
    expect(stoppedActor.activeCount).toBe(0);

    // Explicitly stopped by user -> immediately clears optimistic thinking without waiting 12s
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

  it("filters inline live turns to a single member and hides peer delegations in 1v1 member chat", () => {
    const devActor = makeActor({ id: "dev", title: "dev", role: "foreman" });
    const designActor = makeActor({ id: "design", title: "design", role: "peer" });

    const fullModel = buildInlineLiveTurnModel({
      actors: [devActor, designActor],
      liveWorkCards: [
        {
          actorId: "dev",
          actorLabel: "dev",
          runtime: "antigravity",
          phase: "streaming",
          streamPhase: "final_answer",
          text: "正在处理后端修复",
          transcriptBlocks: [],
          activities: [],
          updatedAt: "2026-12-25T12:00:02Z",
          elapsedSeconds: 2,
          pendingEventId: "u-1",
        },
        {
          actorId: "design",
          actorLabel: "design",
          runtime: "antigravity",
          phase: "streaming",
          streamPhase: "final_answer",
          text: "正在调整顶栏间距",
          transcriptBlocks: [],
          activities: [],
          updatedAt: "2026-12-25T12:00:03Z",
          elapsedSeconds: 3,
          pendingEventId: "u-1",
        },
      ],
      messages: [
        {
          id: "u-1",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-25T12:00:00Z",
          data: { text: "各自推进", to: ["@all"] },
        },
        {
          id: "d-1",
          kind: "chat.message",
          by: "dev",
          ts: "2026-12-25T12:00:01Z",
          data: { text: "请顺手看下样式", to: ["design"] },
        },
      ],
    });

    expect(fullModel.activeCount).toBe(2);
    expect(fullModel.delegations.length).toBe(1);

    const onlyDesign = filterInlineLiveTurnModelForMember(fullModel, "design");
    expect(onlyDesign.activeCount).toBe(1);
    expect(onlyDesign.turns.map((t) => t.actorId)).toEqual(["design"]);
    expect(onlyDesign.delegations).toEqual([]);
    expect(onlyDesign.activeActorIds).toEqual(new Set(["design"]));

    const onlyOther = filterInlineLiveTurnModelForMember(fullModel, "idle-member");
    expect(onlyOther.activeCount).toBe(0);
    expect(onlyOther.turns).toEqual([]);
    expect(onlyOther.delegations).toEqual([]);

    expect(filterInlineLiveTurnModelForMember(fullModel, null)).toBe(fullModel);
  });

  it("ignores idle PTY waiting actors while keeping blocked or actively working PTY actors", () => {
    const waitingPty = makeActor({
      id: "claude-idle",
      title: "claude-idle",
      runtime: "claude",
      runner: "pty",
      effective_working_state: "waiting",
    });
    const blockedPty = makeActor({
      id: "claude-blocked",
      title: "claude-blocked",
      runtime: "claude",
      runner: "pty",
      effective_working_state: "waiting",
      effective_working_reason: "pty_running_state_unknown",
      terminal_program_status: {
        state: "blocked",
        waiting_for: "permission",
        revision: 1,
        session_started_at: "2026-12-25T12:00:00Z",
      },
    } as Partial<Actor>);

    const model = buildInlineLiveTurnModel({
      actors: [waitingPty, blockedPty],
      liveWorkCards: [],
      messages: [],
    });

    expect(model.turns.map((turn) => turn.actorId)).toEqual(["claude-blocked"]);
    expect(model.turns[0].statusKey).toBe("ptyPermission");
    expect(model.activeActorIds.has("claude-idle")).toBe(false);
    expect(model.activeActorIds.has("claude-blocked")).toBe(true);
  });

  it("isolates stoppedUserMessageByActorId per member and supports shared user:<handle> authors", () => {
    const devActor = makeActor({ id: "dev", title: "dev", role: "foreman" });
    const designActor = makeActor({ id: "design", title: "design", role: "peer" });

    const model = buildInlineLiveTurnModel({
      actors: [devActor, designActor],
      liveWorkCards: [
        {
          actorId: "dev",
          actorLabel: "dev",
          runtime: "antigravity",
          phase: "streaming",
          streamPhase: "final_answer",
          text: "dev 正在执行",
          transcriptBlocks: [],
          activities: [],
          updatedAt: "2026-12-25T12:00:03Z",
          elapsedSeconds: 3,
          pendingEventId: "u-shared-1",
        },
        {
          actorId: "design",
          actorLabel: "design",
          runtime: "antigravity",
          phase: "streaming",
          streamPhase: "final_answer",
          text: "design 正在执行",
          transcriptBlocks: [],
          activities: [],
          updatedAt: "2026-12-25T12:00:03Z",
          elapsedSeconds: 3,
          pendingEventId: "u-shared-1",
        },
      ],
      messages: [
        {
          id: "u-shared-1",
          kind: "chat.message",
          by: "user:alice",
          ts: "2026-12-25T12:00:00Z",
          data: { text: "并行处理", to: ["@all"] },
        },
      ],
      stoppedUserMessageByActorId: { design: "u-shared-1" },
    });

    // 停掉 design 后仅收口 design，同群 dev 的实时流保持正常展示。
    expect(model.turns.map((turn) => turn.actorId)).toEqual(["dev"]);
    expect(model.settledActorIds.has("design")).toBe(true);

    // 共享群人类发言 user:alice 同样能触发 0ms 乐观思考态。
    const optimistic = buildInlineLiveTurnModel({
      actors: [
        makeActor({ id: "design", title: "design", role: "peer", effective_working_state: "idle" }),
      ],
      liveWorkCards: [],
      messages: [
        {
          id: "u-shared-2",
          kind: "chat.message",
          by: "user:alice",
          ts: "2026-12-25T12:00:00Z",
          data: { text: "看下界面", to: ["design"] },
        },
      ],
      nowMs: Date.parse("2026-12-25T12:00:02Z"),
    });
    expect(optimistic.turns.map((turn) => turn.actorId)).toEqual(["design"]);
    expect(optimistic.turns[0].phase).toBe("thinking");
  });

  it("interleaves thinking blocks and tool calls in chronological order within timelineSteps", () => {
    const actor: Actor = {
      id: "claude-1",
      title: "Claude",
      runtime: "claude",
      runner: "headless",
      runner_effective: "headless",
      runtime_mode: "structured",
      running: true,
      effective_working_state: "working",
    };
    const card: LiveWorkCard = {
      actorId: "claude-1",
      actorLabel: "Claude",
      runtime: "claude",
      phase: "streaming",
      streamPhase: "commentary",
      text: "",
      transcriptBlocks: [],
      activities: [],
      previewSessions: [
        {
          actorId: "claude-1",
          pendingEventId: "u-order",
          currentStreamId: "st-1",
          phase: "streaming",
          streamPhase: "commentary",
          updatedAt: "2026-12-26T10:00:05Z",
          latestText: "",
          transcriptBlocks: [
            {
              id: "th-1",
              streamId: "st-1",
              streamPhase: "thinking",
              text: "先读取 auth.rs 确认鉴权入口",
              updatedAt: "2026-12-26T10:00:01Z",
              completed: true,
              transient: true,
            },
            {
              id: "th-2",
              streamId: "st-1",
              streamPhase: "thinking",
              text: "已经确认漏了管理员校验，准备修改",
              updatedAt: "2026-12-26T10:00:03Z",
              completed: true,
              transient: true,
            },
          ],
          activities: [
            {
              id: "a-read",
              kind: "read",
              status: "completed",
              summary: "Read auth.rs",
              file_paths: ["src/auth.rs"],
              ts: "2026-12-26T10:00:02Z",
            },
            {
              id: "a-patch",
              kind: "patch",
              status: "started",
              summary: "Edit auth.rs",
              file_paths: ["src/auth.rs"],
              ts: "2026-12-26T10:00:04Z",
            },
          ],
        },
      ],
      updatedAt: "2026-12-26T10:00:05Z",
      streamId: "st-1",
      pendingEventId: "u-order",
    };

    const model = buildInlineLiveTurnModel({
      actors: [actor],
      liveWorkCards: [card],
      messages: [
        {
          id: "u-order",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-26T10:00:00Z",
          data: { text: "修复权限校验" },
        },
      ],
    });

    expect(model.turns[0].timelineSteps.map((s) => s.kind)).toEqual([
      "thinking",
      "read",
      "thinking",
      "patch",
    ]);
    expect(model.turns[0].completedTools.map((s) => s.kind)).toEqual(["read"]);
    expect(model.turns[0].activeTool?.kind).toBe("patch");
  });

  it("preserves an actor's active progress and timer when the user sends a newer message to another actor", () => {
    const devActor: Actor = {
      id: "dev",
      title: "dev",
      role: "peer",
      runtime: "claude",
      runner: "headless",
      enabled: true,
      running: true,
      effective_working_state: "working",
      effective_working_updated_at: "2026-12-26T17:17:28Z",
    };
    const designActor: Actor = {
      id: "design",
      title: "design",
      role: "peer",
      runtime: "antigravity",
      runner: "headless",
      enabled: true,
      running: true,
      effective_working_state: "idle",
    };
    const devCard: LiveWorkCard = {
      actorId: "dev",
      actorLabel: "dev",
      runtime: "claude",
      phase: "streaming",
      streamPhase: "commentary",
      pendingEventId: "u-dev",
      streamId: "s-dev",
      updatedAt: "2026-12-26T17:20:23Z",
      text: "正在改 group_clear.rs",
      activities: [
        {
          id: "a1",
          kind: "command",
          status: "completed",
          summary: "Running cargo test",
          ts: "2026-12-26T17:20:23Z",
        },
      ],
      previewSessions: [
        {
          remoteActorId: "dev",
          pendingEventId: "u-dev",
          currentStreamId: "s-dev",
          phase: "streaming",
          streamPhase: "commentary",
          updatedAt: "2026-12-26T17:20:23Z",
          transcriptBlocks: [
            {
              id: "tb1",
              streamId: "s-dev",
              streamPhase: "commentary",
              text: "正在改 group_clear.rs",
              updatedAt: "2026-12-26T17:20:23Z",
              completed: false,
              transient: false,
            },
          ],
          activities: [
            {
              id: "a1",
              kind: "command",
              status: "completed",
              summary: "Running cargo test",
              ts: "2026-12-26T17:20:23Z",
            },
          ],
        },
      ],
    };

    const model = buildInlineLiveTurnModel({
      actors: [devActor, designActor],
      liveWorkCards: [devCard],
      nowMs: Date.parse("2026-12-26T17:20:39Z"),
      messages: [
        {
          id: "u-dev",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-26T17:17:27Z",
          data: { text: "还在改吗", to: ["dev"] },
        },
        {
          id: "u-design",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-26T17:20:25Z",
          data: { text: "A，这首最佳实践对不对", to: ["design"] },
        },
      ],
    });

    const devTurn = model.turns.find((t) => t.actorId === "dev");
    expect(devTurn).toBeDefined();
    expect(devTurn?.completedTools).toHaveLength(1);
    expect(devTurn?.narrativeBlocks[0]?.text).toContain("group_clear.rs");
    expect(devTurn?.startedAtMs).toBeLessThanOrEqual(Date.parse("2026-12-26T17:20:23Z"));
    expect(devTurn?.startedAtMs).not.toBe(Date.parse("2026-12-26T17:20:25Z"));
  });

  it("strips [NO_REPLY] tails, hides already-settled prose below a newly queued user message, and unwraps export PATH headlines", () => {
    const foreman = makeActor({
      id: "foreman",
      title: "海外业务会议管理平台开发",
      role: "foreman",
      runtime: "antigravity",
      runtime_mode: "acp",
      effective_active_task_id: "standup-turn",
    });
    const settledReplyText =
      "本机 ego-browser 已打开 Mail SSO 登录页：现在只需发我邮箱地址和收到的邮件验证码即可。";
    const envCmd =
      'export PATH="$HOME/.nvm/versions/node/v22.23.5/bin:$HOME/.local/bin:/opt/homebrew/bin:/usr/bin:/bin" && sso-skill status';
    const liveSession = {
      actorId: foreman.id,
      pendingEventId: "standup-notice-1",
      currentStreamId: "gen:standup-turn",
      phase: "streaming",
      streamPhase: "",
      updatedAt: "2026-12-28T04:59:10Z",
      latestText: `${settledReplyText}\n[NO_REPLY]\n[NO_REPLY]`,
      transcriptBlocks: [
        {
          id: "b-1",
          streamId: "gen:standup-turn",
          streamPhase: "",
          text: `${settledReplyText}\n[NO_REPLY]\n[NO_REPLY]`,
          updatedAt: "2026-12-28T04:58:00Z",
          completed: true,
          transient: false,
        },
      ],
      activities: [
        {
          id: "act-1",
          kind: "command",
          status: "started",
          summary: `Run ${envCmd}`,
          command: envCmd,
          ts: "2026-12-28T04:59:00Z",
        },
      ],
    };
    const card: LiveWorkCard = {
      ...liveSession,
      actorLabel: foreman.title!,
      runtime: "antigravity",
      phase: "streaming",
      text: liveSession.latestText,
      streamId: liveSession.currentStreamId,
      previewSessions: [liveSession],
    };

    const model = buildInlineLiveTurnModel({
      actors: [foreman],
      liveWorkCards: [card],
      messages: [
        {
          id: "u-init",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-28T04:49:00Z",
          data: { text: "帮我接通 Mail SSO" },
        },
        {
          id: "a-settled",
          kind: "chat.message",
          by: "foreman",
          ts: "2026-12-28T04:50:00Z",
          data: { text: settledReplyText, to: ["user"], reply_to: "u-init" },
        },
        {
          id: "u-queued",
          kind: "chat.message",
          by: "user",
          ts: "2026-12-28T04:59:05Z",
          data: { text: "266608 这个", to: ["@foreman"] },
        },
      ],
    });

    expect(model.turns).toHaveLength(1);
    const turn = model.turns[0];
    expect(turn.narrativeBlocks).toHaveLength(0);
    expect(turn.completedTools.filter((step) => step.kind === "commentary")).toHaveLength(0);
    expect(turn.activeTool?.summary).toBe("sso-skill status");
  });
});
