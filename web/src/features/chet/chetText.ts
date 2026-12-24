/** Host refusals in the user's language; anything else keeps the host's detail. */
export function chetRefusalText(
  t: (key: string, options?: Record<string, unknown>) => string,
  code: string,
  message: string,
): string {
  if (code === "codex_voice_recovery_pending") return t("chet.errors.recoveryPending");
  if (code === "codex_voice_restarting") return t("chet.errors.restarting");
  if (code === "chet_stopped") return t("chet.errors.stopped");
  if (code === "chet_restart_required") return t("chet.restartRequired.composer");
  if (code === "read_only") return t("chet.errors.readOnly");
  if (["unauthorized", "auth_required", "admin_required", "permission_denied"].includes(code)) {
    return t("chet.errors.permission");
  }
  return t("chet.errors.invalid", { detail: message || code });
}

const IM_PLATFORM_FALLBACKS: Record<string, string> = {
  dingtalk: "DingTalk",
  feishu: "Feishu",
  telegram: "Telegram",
  slack: "Slack",
  discord: "Discord",
  mattermost: "Mattermost",
  wecom: "WeCom",
  weixin: "Weixin",
};

export function formatImPlatformLabel(
  platform: string,
  t: (key: string, options?: Record<string, unknown>) => string,
): string {
  const normalized = platform.trim().toLowerCase();
  return t(`chet.im.platforms.${normalized}`, {
    defaultValue: IM_PLATFORM_FALLBACKS[normalized] || platform || "IM",
  });
}

/** Formats byte counts into compact human-readable sizes for attachment chips. */
export function formatAttachmentSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb >= 100 ? Math.round(kb) : kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb >= 100 ? Math.round(mb) : mb.toFixed(1)} MB`;
  const gb = mb / 1024;
  return `${gb.toFixed(1)} GB`;
}

/** Shortens long opaque IM chat IDs while keeping both ends recognizable. */
export function truncateChatId(chatId: string, head = 6, tail = 5): string {
  const trimmed = chatId.trim();
  if (trimmed.length <= head + tail + 3) return trimmed;
  return `${trimmed.slice(0, head)}…${trimmed.slice(-tail)}`;
}
