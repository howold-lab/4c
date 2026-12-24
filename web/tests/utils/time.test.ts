import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { formatMessageTimestamp } from "../../src/utils/time";

describe("formatMessageTimestamp", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("formats messages from prior years with full date and time", () => {
    const now = new Date(2026, 2, 23, 12, 34, 56);
    vi.setSystemTime(now);
    const value = new Date(2025, 10, 18, 8, 9);
    expect(formatMessageTimestamp(value.toISOString())).toBe("2025-11-18 08:09");
  });

  it("passes through invalid timestamps", () => {
    expect(formatMessageTimestamp("not-a-date")).toBe("not-a-date");
    expect(formatMessageTimestamp(undefined)).toBe("—");
  });
});
