import { describe, expect, it } from "vitest";
import {
  stripSettledReplyFromStreamBlock,
  stripShellEnvSetupPrefix,
  stripSilentStreamTokens,
} from "./streamSanitizers";
import { buildWorkTimelineStepFromActivity, cleanWorkToolSummary } from "./workRhythmModel";

describe("streamSanitizers", () => {
  it("strips standalone, stacked, and edge-glued [NO_REPLY] tokens while preserving mid-sentence mentions", () => {
    expect(stripSilentStreamTokens("[NO_REPLY]")).toBe("");
    expect(stripSilentStreamTokens("[NO_REPLY]\n[NO_REPLY]")).toBe("");
    expect(stripSilentStreamTokens("`[NO_REPLY]`\n<NO_REPLY>")).toBe("");
    expect(
      stripSilentStreamTokens("现在只需两步：发我邮箱验证码即可。\n[NO_REPLY]\n[NO_REPLY]"),
    ).toBe("现在只需两步：发我邮箱验证码即可。");
    expect(stripSilentStreamTokens("[NO_REPLY][NO_REPLY]确认已修复")).toBe("确认已修复");
    expect(stripSilentStreamTokens("确认已修复[NO_REPLY]")).toBe("确认已修复");
    expect(stripSilentStreamTokens("[NO_REPLY]\n[NO_RE")).toBe("");
    expect(stripSilentStreamTokens("JSON 示例：\n[")).toBe("JSON 示例：\n[");
    expect(stripSilentStreamTokens("正文里提到 [NO_REPLY] 标记不应被删掉")).toBe(
      "正文里提到 [NO_REPLY] 标记不应被删掉",
    );
  });

  it("deduplicates single and stacked already-settled ledger replies even when trailing [NO_REPLY] tokens were appended", () => {
    const settled1 = "第一阶段：已完成本机 Mail SSO 页面跳转并通过钉钉登录预认证。";
    const settled2 =
      "本机 ego-browser 已打开 Mail SSO 登录页，收到邮件验证码后发给我即可完成回调。";
    const pollutedStream = `${settled2}\n[NO_REPLY]\n[NO_REPLY]`;
    expect(stripSettledReplyFromStreamBlock(pollutedStream, [settled1, settled2])).toBe("");
    expect(
      stripSettledReplyFromStreamBlock(`${settled1}\n\n${settled2}\n[NO_REPLY]`, [
        settled1,
        settled2,
      ]),
    ).toBe("");
    expect(
      stripSettledReplyFromStreamBlock(`${settled1}\n\n${settled2}\n\n新的增量跟进结论`, [
        settled1,
        settled2,
      ]),
    ).toBe("新的增量跟进结论");
  });

  it("strips leading export PATH / nvm env setup boilerplate from command headlines while keeping raw inputDetail", () => {
    const envPrefix =
      'export PATH="$HOME/.nvm/versions/node/v22.23.5/bin:$HOME/.local/bin:/opt/homebrew/bin:/usr/bin:/bin"';

    expect(stripShellEnvSetupPrefix(`${envPrefix} && sso-skill login --verify`)).toBe(
      "sso-skill login --verify",
    );
    // Backend `split_whitespace().join(" ")` flattens multiline shell scripts into space-separated tokens.
    expect(stripShellEnvSetupPrefix(`${envPrefix} ego-browser snapshot`)).toBe(
      "ego-browser snapshot",
    );
    expect(
      stripShellEnvSetupPrefix(`source "$HOME/.nvm/nvm.sh" && ${envPrefix}; pnpm -C web test`),
    ).toBe("pnpm -C web test");

    // Standalone export or query flags must never be blanked out.
    expect(stripShellEnvSetupPrefix(envPrefix)).toBe(envPrefix);
    expect(stripShellEnvSetupPrefix("export -p")).toBe("export -p");
    expect(stripShellEnvSetupPrefix("cd web && npm test")).toBe("cd web && npm test");

    expect(cleanWorkToolSummary(`Run ${envPrefix} && sso-skill status`).label).toBe(
      "sso-skill status",
    );

    const step = buildWorkTimelineStepFromActivity({
      id: "cmd-1",
      kind: "command",
      status: "completed",
      summary: `Run ${envPrefix} && sso-skill status`,
      command: `${envPrefix} && sso-skill status`,
    });
    expect(step.verb).toBe("Run");
    expect(step.target).toBe("sso-skill status");
    expect(step.inputDetail).toContain(envPrefix);
    expect(step.inputDetail).toContain("sso-skill status");
  });
});
