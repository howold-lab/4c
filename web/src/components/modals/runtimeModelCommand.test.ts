import { describe, expect, it } from "vite-plus/test";
import { readEffort, readModel, withModelSelection } from "./runtimeModelCommand";

const codex =
  "codex -c shell_environment_policy.inherit=all --dangerously-bypass-approvals-and-sandbox --search";

describe("Codex model arguments", () => {
  it("reads the model and effort in any supported spelling", () => {
    expect(readModel(`${codex} -m gpt-6.3-astra`)).toBe("gpt-6.3-astra");
    expect(readModel(`${codex} --model=gpt-6-luna`)).toBe("gpt-6-luna");
    expect(readModel(`${codex} --model "gpt-6-sol"`)).toBe("gpt-6-sol");
    expect(readModel(codex)).toBe("");
    expect(readEffort("codex", `${codex} -c model_reasoning_effort=high`)).toBe("high");
    expect(readEffort("codex", `${codex} -c 'model_reasoning_effort="xhigh"'`)).toBe("xhigh");
    expect(readEffort("codex", codex)).toBe("");
  });

  it("replaces an earlier choice and keeps every other argument", () => {
    const chosen = withModelSelection(
      "codex",
      `${codex} -m gpt-6-luna -c model_reasoning_effort=low`,
      { model: "gpt-6.3-astra", effort: "medium" },
    );
    expect(chosen).toBe(`${codex} -m gpt-6.3-astra -c model_reasoning_effort=medium`);
  });

  it("returns to the Codex default when a value is cleared", () => {
    expect(
      withModelSelection("codex", `${codex} --model=gpt-6-luna -c model_reasoning_effort=high`, {
        model: "",
        effort: "",
      }),
    ).toBe(codex);
    expect(withModelSelection("codex", codex, { model: "gpt-6-sol", effort: "" })).toBe(
      `${codex} -m gpt-6-sol`,
    );
  });
});

describe("Claude model arguments", () => {
  const claude = 'claude --settings \'{"worktree":{"bgIsolation":"none"}}\'';

  it("writes --model and --effort and replaces an earlier choice", () => {
    const chosen = withModelSelection("claude", `${claude} --model sonnet --effort=low`, {
      model: "opus",
      effort: "high",
    });
    expect(chosen).toBe(`${claude} --model opus --effort high`);
    expect(readModel(chosen)).toBe("opus");
    expect(readEffort("claude", chosen)).toBe("high");
    expect(withModelSelection("claude", chosen, { model: "", effort: "" })).toBe(claude);
  });
});

describe("Antigravity model arguments", () => {
  it("writes only --model, since the effort is part of the model ID", () => {
    const base = "agy --dangerously-skip-permissions";
    const chosen = withModelSelection("antigravity", `${base} --model gemini-4-neon-low`, {
      model: "gemini-4-neon-high",
      effort: "max",
    });
    expect(chosen).toBe(`${base} --model gemini-4-neon-high`);
    expect(readEffort("antigravity", chosen)).toBe("");
  });
});
