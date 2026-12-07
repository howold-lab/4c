import { apiJson } from "./base";

export type ClaudeLimitWindow = { used_pct: number | null; reset_at: string | null };

export type ClaudeLimitAccount = {
  directory: string;
  display_name: string | null;
  email: string | null;
  observed_at: string | null;
  five_hour: ClaudeLimitWindow;
  seven_day: ClaudeLimitWindow;
};

export type ClaudeLimits = { installed: boolean; accounts: ClaudeLimitAccount[] };

export type AntigravityQuotaBucket = {
  id: string;
  remaining_pct: number | null;
  used_pct: number | null;
  remaining_amount: number | null;
  reset_at: string | null;
  reset_in_seconds: number | null;
  disabled: boolean;
};

export type AntigravityLimits = {
  configured: boolean;
  observed_at: string | null;
  plan_tier: string | null;
  email: string | null;
  model: string | null;
  buckets: AntigravityQuotaBucket[];
};

/** Claude subscription limits from the claude-statusline skill's usage records (read-only). */
export async function fetchClaudeLimits(init?: RequestInit) {
  return apiJson<ClaudeLimits>("/api/v1/usage/claude-limits", { cache: "no-store", ...init });
}

/** Antigravity CLI quota buckets recorded by its statusLine hook (read-only). */
export async function fetchAntigravityLimits(init?: RequestInit) {
  return apiJson<AntigravityLimits>("/api/v1/usage/antigravity-limits", {
    cache: "no-store",
    ...init,
  });
}
