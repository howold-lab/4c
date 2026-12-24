import { describe, expect, it } from "vite-plus/test";

import { actorSupportsNewSession } from "../../src/components/AgentTab.model";

describe("AgentTab stopped terminal tail model", () => {
  it("offers a new session for both Hermes modes", () => {
    expect(actorSupportsNewSession("hermes", "default")).toBe(true);
    expect(actorSupportsNewSession("hermes", "acp")).toBe(true);
  });
  it.each(["kimi", "auggie", "kiro", "droid", "qoder", "vibe"])(
    "only offers managed reset for %s in ACP mode",
    (runtime) => {
      expect(actorSupportsNewSession(runtime, "acp")).toBe(true);
      expect(actorSupportsNewSession(runtime, "default")).toBe(false);
    },
  );
});
