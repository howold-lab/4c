import { describe, expect, it } from "vitest";
import { commandChangesWithMode, initialRuntimeMode } from "./runtimeModes";

describe("runtimeModes", () => {
  it.each(["antigravity", "kimi", "acp_plugin"])(
    "defaults active ACP-capable runtime %s to acp mode",
    (runtime) => {
      expect(initialRuntimeMode(runtime)).toBe("acp");
    },
  );

  it.each(["claude", "codex", "opencode", "custom", "cursor", "copilot", "hermes", "pi", "web_model"])(
    "keeps non-ACP or retired runtime %s in default mode",
    (runtime) => {
      expect(initialRuntimeMode(runtime)).toBe("default");
    },
  );

  it("only marks qoder and vibe as changing command line with mode", () => {
    expect(commandChangesWithMode("qoder")).toBe(true);
    expect(commandChangesWithMode("vibe")).toBe(true);
    expect(commandChangesWithMode("antigravity")).toBe(false);
    expect(commandChangesWithMode("copilot")).toBe(false);
  });
});
