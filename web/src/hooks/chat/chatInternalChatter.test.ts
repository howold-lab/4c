import { describe, expect, it } from "vite-plus/test";
import type { LedgerEvent } from "../../types";
import {
  collapseInternalAgentChatter,
  countInternalAgentChatter,
  findChatterGroupIdForEvent,
  formatInternalChatterParticipants,
  formatInternalChatterTooltip,
  isInternalAgentChatter,
} from "./chatInternalChatter";

function msg(
  id: string,
  by: string,
  to: string[],
  extra?: Partial<LedgerEvent> & { dataExtra?: Record<string, unknown> },
): LedgerEvent {
  return {
    id,
    ts: `2026-12-23T11:00:0${id.slice(-1)}Z`,
    kind: "chat.message",
    group_id: "g1",
    by,
    data: { text: `msg ${id}`, to, ...(extra?.dataExtra ?? {}) },
    ...extra,
  };
}

describe("chatInternalChatter", () => {
  it("classifies pure agent-to-agent messages as internal chatter and keeps user/broadcast/question messages visible", () => {
    expect(isInternalAgentChatter(msg("1", "claude-1", ["design"]))).toBe(true);
    expect(isInternalAgentChatter(msg("2", "design", ["claude-1", "agy"]))).toBe(true);
    expect(isInternalAgentChatter(msg("3", "user", ["claude-1"]))).toBe(false);
    expect(isInternalAgentChatter(msg("4", "design", ["user"]))).toBe(false);
    expect(isInternalAgentChatter(msg("5", "design", ["@user"]))).toBe(false);
    expect(isInternalAgentChatter(msg("6", "claude-1", ["@all"]))).toBe(false);
    expect(isInternalAgentChatter(msg("7", "claude-1", []))).toBe(false);
    expect(
      isInternalAgentChatter(
        msg("8", "claude-1", ["design"], { dataExtra: { question: { v: 1, prompt: "pick one" } } }),
      ),
    ).toBe(false);
    expect(isInternalAgentChatter(msg("9", "claude-1", ["design"], { _streaming: true }))).toBe(
      false,
    );
    expect(
      isInternalAgentChatter(
        msg("10", "claude-1", ["design"], { dataExtra: { dst_group_id: "g2" } }),
      ),
    ).toBe(false);
    // 跨组收进、跨设备 Connect、共享工作组及外部桥接消息必须原样正常显示，不得折叠。
    expect(
      isInternalAgentChatter(
        msg("11", "connect:12D3KooWJ88grhDGasQ6CHSBhYzzz", ["waterbang"], {
          dataExtra: { src_instance_id: "inst-2", src_group_id: "g_dispatch" },
        }),
      ),
    ).toBe(false);
    expect(
      isInternalAgentChatter(
        msg("12", "group_bridge:g_other", ["waterbang"], {
          dataExtra: { src_group_id: "g_other" },
        }),
      ),
    ).toBe(false);
    expect(isInternalAgentChatter(msg("13", "g2::worker", ["claude-1"]))).toBe(false);
    expect(
      isInternalAgentChatter(
        msg("14", "claude-1", ["design"], { dataExtra: { dst_instance_id: "inst-remote" } }),
      ),
    ).toBe(false);
    expect(
      isInternalAgentChatter(
        msg("15", "peer-a", ["waterbang"], {
          dataExtra: { sg: { author: "peer-a", seq: 3, wire_group: "g_shared" } },
        }),
      ),
    ).toBe(false);
    expect(
      isInternalAgentChatter(
        msg("16", "remote-user", ["claude-1"], { dataExtra: { source_platform: "dingtalk" } }),
      ),
    ).toBe(false);
  });

  it("collapses contiguous internal segments into single placeholder rows and preserves surrounding user messages", () => {
    const events = [
      msg("e1", "user", ["claude-1"]),
      msg("e2", "claude-1", ["design"]),
      msg("e3", "design", ["claude-1"]),
      msg("e4", "claude-1", ["user"]),
      msg("e5", "testagy", ["claude-1"]),
    ];
    const collapsed = collapseInternalAgentChatter(events, { enabled: true });
    expect(collapsed).toHaveLength(4);
    expect(collapsed[0].id).toBe("e1");
    expect(collapsed[1]._chatterGroup?.groupId).toBe("chatter:e2");
    expect(collapsed[1]._chatterGroup?.events.map((e) => e.id)).toEqual(["e2", "e3"]);
    expect(collapsed[1]._chatterGroup?.senders).toEqual(["claude-1", "design"]);
    expect(collapsed[2].id).toBe("e4");
    expect(collapsed[3]._chatterGroup?.groupId).toBe("chatter:e5");
    expect(collapsed[3]._chatterGroup?.events.map((e) => e.id)).toEqual(["e5"]);
  });

  it("reveals segments that are explicitly expanded or contain a jump/highlight target", () => {
    const events = [
      msg("e1", "user", ["claude-1"]),
      msg("e2", "claude-1", ["design"]),
      msg("e3", "design", ["claude-1"]),
      msg("e4", "claude-1", ["user"]),
    ];

    const expanded = collapseInternalAgentChatter(events, {
      enabled: true,
      expandedGroupIds: new Set(["chatter:e2"]),
    });
    expect(expanded.map((e) => e.id)).toEqual(["e1", "e2", "e3", "e4"]);
    expect(expanded[1]._chatterExpandedHeader).toEqual({
      groupId: "chatter:e2",
      count: 2,
      senders: ["claude-1", "design"],
    });

    const revealedByJump = collapseInternalAgentChatter(events, {
      enabled: true,
      keepVisibleIds: new Set(["e3"]),
    });
    expect(revealedByJump.map((e) => e.id)).toEqual(["e1", "e2", "e3", "e4"]);
    expect(revealedByJump[1]._chatterExpandedHeader?.groupId).toBe("chatter:e2");
  });

  it("counts internal chatter segments and resolves target event ids back to their group id", () => {
    const events = [
      msg("e1", "user", ["claude-1"]),
      msg("e2", "claude-1", ["design"]),
      msg("e3", "design", ["claude-1"]),
      msg("e4", "claude-1", ["user"]),
      msg("e5", "testagy", ["claude-1"]),
    ];
    expect(countInternalAgentChatter(events)).toEqual({ groups: 2, messages: 3 });
    expect(findChatterGroupIdForEvent(events, "e3")).toBe("chatter:e2");
    expect(findChatterGroupIdForEvent(events, "e5")).toBe("chatter:e5");
    expect(findChatterGroupIdForEvent(events, "e1")).toBeNull();
  });

  it("formats sender-to-recipient directions clearly for single, multi-recipient, fan-in, and two-way chatter", () => {
    const names = new Map([
      ["claude-1", "dev"],
      ["agy", "AGY CLI"],
    ]);

    // 单个发件人发给多个收件人（单条或多条）
    expect(
      formatInternalChatterParticipants(
        { senders: ["design"], recipients: ["claude-1", "agy"] },
        names,
      ),
    ).toBe("design → dev、AGY CLI");

    expect(
      formatInternalChatterParticipants(
        { senders: ["design"], recipients: ["claude-1", "agy", "testagy"] },
        names,
      ),
    ).toBe("design → dev、AGY CLI +1");

    // 两人互相来回协作
    expect(
      formatInternalChatterParticipants(
        { senders: ["claude-1", "design"], recipients: ["design", "claude-1"] },
        names,
      ),
    ).toBe("dev ↔ design");

    // 多人发给同一位收件人
    expect(
      formatInternalChatterParticipants(
        { senders: ["design", "agy"], recipients: ["claude-1"] },
        names,
      ),
    ).toBe("design、AGY CLI → dev");

    // 三人及以上多向互发汇总全部参与方
    expect(
      formatInternalChatterParticipants(
        { senders: ["claude-1", "design"], recipients: ["design", "agy"] },
        names,
      ),
    ).toBe("dev、design、AGY CLI");

    // 悬停明细按顺序列出每条收发方向
    expect(
      formatInternalChatterTooltip(
        { events: [msg("e1", "design", ["claude-1", "agy"]), msg("e2", "claude-1", ["design"])] },
        names,
      ),
    ).toBe("design → dev、AGY CLI\ndev → design");
  });
});
