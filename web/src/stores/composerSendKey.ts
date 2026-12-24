type EnterKeystroke = Pick<KeyboardEvent, "key" | "shiftKey" | "altKey" | "ctrlKey" | "metaKey">;

/**
 * 默认 Enter 发送（Shift+Enter / Alt+Enter 换行），同时继续支持 Ctrl/Cmd+Enter 发送。
 * 输入法组合态（IME composition）由调用方提前过滤。
 */
export function isComposerSendKeystroke(event: EnterKeystroke): boolean {
  if (event.key !== "Enter") return false;
  if (event.ctrlKey || event.metaKey) return true;
  return !event.shiftKey && !event.altKey;
}
