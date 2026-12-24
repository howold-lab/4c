import { describe, expect, it } from "vite-plus/test";

import { buildReplyComposerState } from "./chatReply";
import type { LedgerEvent } from "../types";

describe("buildReplyComposerState", () => {
  it("labels both directions with the remote Group and participants, never the local sender", () => {
    for (const data of [
      {
        src_instance_id: "remote",
        src_group_id: "g-b",
        src_group_title: "Harbor",
        src_instance_name: "Office",
        sender_title: "Pilot",
      },
      {
        dst_instance_id: "remote",
        dst_group_id: "g-b",
        dst_group_title: "Harbor",
        dst_instance_name: "Office",
        dst_actor_titles: { pilot: "Pilot" },
        dst_to: ["pilot"],
        sender_title: "Me",
      },
    ]) {
      const state = buildReplyComposerState(
        { id: "source", kind: "chat.message", by: "user", data },
        "g-a",
        [],
        null,
      );
      expect(state).toMatchObject({
        destGroupId: "g-a",
        toText: "",
        replyTarget: {
          eventId: "source",
          by: "Office / Harbor · Pilot",
          connectInstanceId: "remote",
        },
      });
    }
  });

  it("does not route historical remote replies to a same-ID local Actor", () => {
    const event: LedgerEvent = {
      id: "evt_reply",
      kind: "chat.message",
      by: "peer1",
      data: {
        text: "local actor reply",
        to: ["user"],
        reply_to: "evt_remote_copy",
        source_platform: "group_bridge_session",
        source_user_name: "Remote group",
        source_user_id: "peer_remote",
      },
    };

    const state = buildReplyComposerState(event, "g_local", [{ id: "peer1" } as never], {
      default_send_to: "foreman",
    } as never);

    expect(state).toBeNull();
  });
});

it("addresses a correction to the requester after a Chet answer in this Group", () => {
  const event: LedgerEvent = {
    id: "answer",
    kind: "chat.message",
    by: "svc:chet",
    data: { to: ["peer"], _cccc_chet_group_generation: "gen-2", _cccc_chet_on_behalf_of: "user" },
  };
  const reply = buildReplyComposerState(event, "g_local", [], undefined, "gen-2");
  expect(reply?.toText).toBe("peer");
  expect(reply?.replyTarget.toChet).toBeUndefined();
  expect(buildReplyComposerState(event, "g_local", [], undefined, "other")?.toText).toBe("");
});

it("answers an unavailable sender's message to the message's own audience", () => {
  const event = (to: string[]): LedgerEvent => ({
    id: "notice",
    kind: "chat.message",
    by: "hub-orchestrator",
    data: { text: "review comment", to },
  });
  const actors = [{ id: "foreman" } as never];
  const settings = { default_send_to: "foreman" } as never;
  const toForeman = buildReplyComposerState(event(["@foreman"]), "g_local", actors, settings);
  expect(toForeman?.toText).toBe("@foreman");
  expect(toForeman?.replyTarget.by).toBe("hub-orchestrator");
  expect(buildReplyComposerState(event(["user"]), "g_local", actors, settings)?.toText).toBe(
    "@foreman",
  );
  expect(
    buildReplyComposerState(event(["user"]), "g_local", actors, {
      default_send_to: "broadcast",
    } as never)?.toText,
  ).toBe("");
});
