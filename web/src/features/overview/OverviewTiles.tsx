import { useEffect, useMemo, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type {
  AntigravityLimits,
  AntigravityQuotaBucket,
  ClaudeLimitWindow,
  ClaudeLimits,
} from "../../services/api/claudeUsage";
import { useUnattendedStore } from "../../stores/useUnattendedStore";
import { groupShortName } from "./groupBadge";
import { oneLine } from "./plainText";
import { isStale, msUntilReset, quotaTone } from "./quotaModel";
import { useAge } from "./useAge";
import { agentTone, isBusy, sortAgents } from "./agentModel";
import type { OverviewAgent } from "./useOverviewData";

const BUSY_SHOWN = 8;

function runtimeShortLabel(runtime: string): string {
  const key = runtime.trim().toLowerCase();
  if (key === "antigravity") return "agy";
  if (key === "claude") return "Claude";
  if (key === "codex") return "Codex";
  if (key === "gemini") return "Gemini";
  if (key === "opencode") return "OpenCode";
  if (key === "pi") return "Pi";
  return runtime.trim() || "—";
}

function runtimeFullLabel(runtime: string): string {
  const key = runtime.trim().toLowerCase();
  if (key === "antigravity") return "Antigravity (agy)";
  return runtimeShortLabel(runtime);
}

function isPrimaryRuntime(runtime: string): boolean {
  return runtime.trim().toLowerCase() === "antigravity";
}

function Tile({
  title,
  aside,
  name,
  children,
}: {
  title: string;
  aside?: string;
  name: string;
  children: ReactNode;
}) {
  return (
    <section className="flex min-w-0 flex-col overflow-hidden px-[18px] py-4" data-overview-tile={name}>
      <header className="flex min-w-0 items-baseline gap-2 text-xs">
        <h2 className="shrink-0 font-medium" data-overview-tile-title>
          {title}
        </h2>
        {aside ? (
          <span className="ml-auto truncate" data-overview-tile-aside>
            {aside}
          </span>
        ) : null}
      </header>
      {children}
    </section>
  );
}

function useDuration() {
  const { t } = useTranslation("layout");
  return (ms: number) => {
    const minutes = Math.max(1, Math.round(ms / 60_000));
    if (minutes < 60) return t("overview.quota.minutes", { count: minutes });
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return t("overview.quota.hoursMinutes", { hours, minutes: minutes % 60 });
    return t("overview.quota.daysHours", { days: Math.floor(hours / 24), hours: hours % 24 });
  };
}

function usedPct(window: ClaudeLimitWindow): number | null {
  return typeof window.used_pct === "number" ? Math.round(window.used_pct) : null;
}

function Ring({ radius, used, name }: { radius: number; used: number | null; name: string }) {
  const length = 2 * Math.PI * radius;
  const filled = (Math.min(100, Math.max(0, used ?? 0)) / 100) * length;
  return (
    <g data-quota-ring={name} data-tone={quotaTone(used)}>
      <circle cx="48" cy="48" r={radius} fill="none" strokeWidth="7" data-quota-ring-track />
      <circle
        cx="48"
        cy="48"
        r={radius}
        fill="none"
        strokeWidth="7"
        strokeLinecap="round"
        strokeDasharray={`${filled} ${length}`}
        transform="rotate(-90 48 48)"
        data-quota-ring-fill
      />
    </g>
  );
}

/** The Claude quota as two rings: the 5-hour window outside, the 7-day window inside. */
export function QuotaTile({ limits }: { limits: ClaudeLimits | null }) {
  const { t } = useTranslation("layout");
  const age = useAge();
  const duration = useDuration();
  const account = limits?.accounts[0];
  const stale = account ? isStale(account.observed_at) : false;
  const row = (label: string, window: ClaudeLimitWindow, name: string) => {
    const used = usedPct(window);
    const left = msUntilReset(window);
    return (
      <div data-quota-window={name} data-tone={quotaTone(used)}>
        <p className="text-[12.5px]" data-quota-label>
          <i aria-hidden="true" data-quota-key />
          <b data-quota-used>{used === null ? "—" : `${used}%`}</b>
          {label}
        </p>
        <p className="text-[11.5px]" data-quota-reset>
          {left === null
            ? ""
            : left === 0
              ? t("overview.quota.reset")
              : t("overview.quota.resetsIn", { time: duration(left) })}
        </p>
      </div>
    );
  };
  return (
    <Tile
      name="quota"
      title={t("overview.quota.title")}
      aside={
        account
          ? stale
            ? t("overview.quota.stale", { age: age(account.observed_at) })
            : t("overview.quota.updated", { age: age(account.observed_at) })
          : undefined
      }
    >
      {!account ? (
        <p className="mt-3 text-[12.5px] leading-5" data-overview-tile-empty>
          {limits?.installed === false
            ? t("overview.quota.notInstalled")
            : t("overview.quota.waiting")}
        </p>
      ) : (
        <div
          className="mt-3 flex items-center gap-4"
          data-quota-account
          data-stale={stale ? "" : undefined}
          title={t("overview.quota.note")}
        >
          <svg width="88" height="88" viewBox="0 0 96 96" className="shrink-0" aria-hidden="true">
            <Ring radius={42} used={usedPct(account.five_hour)} name="five" />
            <Ring radius={31} used={usedPct(account.seven_day)} name="seven" />
            <text x="48" y="54" textAnchor="middle" data-quota-center>
              {usedPct(account.five_hour) === null ? "—" : `${usedPct(account.five_hour)}%`}
            </text>
          </svg>
          <div className="grid min-w-0 gap-2.5">
            {row(t("overview.tiles.fiveHour"), account.five_hour, "five")}
            {row(t("overview.tiles.sevenDay"), account.seven_day, "seven")}
          </div>
        </div>
      )}
    </Tile>
  );
}

/** Calm, scannable list of active agents and a quiet strip for idle/stopped ones. */
export function AgentsTile({
  agents,
  titles,
  onOpenGroup,
}: {
  agents: OverviewAgent[];
  titles: Record<string, string>;
  onOpenGroup: (groupId: string) => void;
}) {
  const { t } = useTranslation("layout");
  const age = useAge();
  const sorted = sortAgents(agents);
  const busy = sorted.filter(isBusy);
  const quiet = sorted.filter((agent) => !isBusy(agent));
  const shownBusy = busy.slice(0, BUSY_SHOWN);
  const extraBusy = busy.length - shownBusy.length;

  return (
    <Tile
      name="agents"
      title={t("overview.tiles.agents")}
      aside={
        agents.length
          ? t("overview.tiles.agentsAside", {
              busy: busy.length,
              idle: quiet.length,
            })
          : undefined
      }
    >
      {agents.length === 0 ? (
        <p className="mt-3 text-[12.5px]" data-overview-tile-empty>
          {t("overview.loading")}
        </p>
      ) : (
        <div className="mt-3 flex min-w-0 flex-1 flex-col justify-between gap-3">
          {shownBusy.length > 0 ? (
            <ul className="grid min-w-0 gap-1" data-overview-agent-list>
              {shownBusy.map((agent) => {
                const tone = agentTone(agent);
                const fullGroup = titles[agent.groupId] ?? agent.groupId;
                const shortGroup = groupShortName(fullGroup);
                const showTitle =
                  agent.title &&
                  agent.title !== shortGroup &&
                  agent.title !== fullGroup &&
                  !agent.title.includes(shortGroup);
                const detail = agent.blockers[0] || agent.focus;
                const rt = agent.runtime.trim();
                return (
                  <li key={`${agent.groupId}:${agent.actorId}`} className="min-w-0">
                    <button
                      type="button"
                      onClick={() => onOpenGroup(agent.groupId)}
                      title={`${agent.title} · ${fullGroup} · ${t(`overview.state.${tone}`)}`}
                      aria-label={`${agent.title} · ${fullGroup} · ${t(`overview.state.${tone}`)}`}
                      className="flex w-full min-w-0 items-start gap-2.5 rounded-xl px-2.5 py-2 text-left transition-colors"
                      data-overview-agent={tone}
                    >
                      <i
                        aria-hidden="true"
                        className="mt-[6px] shrink-0"
                        data-overview-agent-dot={tone}
                      />
                      <span className="min-w-0 flex-1 overflow-hidden">
                        <span className="flex min-w-0 items-center gap-2">
                          <span
                            className="truncate text-[13px] font-medium"
                            data-overview-agent-now
                          >
                            {shortGroup}
                          </span>
                          {showTitle ? (
                            <span className="truncate text-[12px]" data-overview-agent-meta>
                              {agent.title}
                            </span>
                          ) : null}
                          <span className="ml-auto flex shrink-0 items-center gap-1.5">
                            {rt ? (
                              <span
                                className="rounded px-1.5 py-[1px] text-[10.5px] font-medium"
                                data-overview-runtime-tag={
                                  isPrimaryRuntime(rt) ? "primary" : "secondary"
                                }
                              >
                                {runtimeShortLabel(rt)}
                              </span>
                            ) : null}
                            <span className="text-[11px]" data-overview-agent-meta>
                              {agent.updatedAt ? age(agent.updatedAt) : t(`overview.state.${tone}`)}
                            </span>
                          </span>
                        </span>
                        {detail ? (
                          <span
                            className="mt-0.5 block truncate text-[12px] leading-5"
                            data-overview-agent-detail
                          >
                            {oneLine(detail)}
                          </span>
                        ) : null}
                      </span>
                    </button>
                  </li>
                );
              })}
              {extraBusy > 0 ? (
                <li className="px-2.5 pt-1 text-[11.5px]" data-overview-agent-meta>
                  {t("overview.tiles.moreBusy", { count: extraBusy })}
                </li>
              ) : null}
            </ul>
          ) : (
            <p className="py-2 text-[13px]" data-overview-agent-none>
              {t("overview.tiles.noneBusy")}
            </p>
          )}

          {quiet.length > 0 ? (
            <div
              className="flex flex-wrap items-center gap-1.5 pt-2.5"
              data-overview-quiet-list
            >
              <span className="mr-0.5 text-[11px]" data-overview-agent-meta>
                {t("overview.tiles.idleSection")}
              </span>
              {quiet.map((agent) => {
                const tone = agentTone(agent);
                const fullGroup = titles[agent.groupId] ?? agent.groupId;
                const shortGroup = groupShortName(fullGroup);
                return (
                  <button
                    key={`${agent.groupId}:${agent.actorId}`}
                    type="button"
                    onClick={() => onOpenGroup(agent.groupId)}
                    title={`${agent.title} · ${fullGroup} · ${t(`overview.state.${tone}`)}`}
                    aria-label={`${agent.title} · ${fullGroup} · ${t(`overview.state.${tone}`)}`}
                    className="inline-flex max-w-[10rem] items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11.5px] transition-colors"
                    data-overview-quiet={tone}
                  >
                    <i aria-hidden="true" data-overview-agent-dot={tone} />
                    <span className="truncate">{shortGroup}</span>
                  </button>
                );
              })}
            </div>
          ) : null}
        </div>
      )}
    </Tile>
  );
}

function clock(ts: string, locale: string) {
  return new Date(ts).toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
}

function bucketLabel(id: string): string {
  const key = id.trim().toLowerCase();
  if (key === "gemini-5h" || key === "gemini-five-hour") return "Gemini · 5h";
  if (key === "gemini-weekly") return "Gemini · 7d";
  if (key === "3p-5h" || key === "3p-five-hour") return "Claude/GPT · 5h";
  if (key === "3p-weekly") return "Claude/GPT · 7d";
  if (key === "claude-5h" || key === "claude-five-hour") return "Claude · 5h";
  if (key === "claude-weekly") return "Claude · 7d";
  return id.replace(/[-_]+/g, " ");
}

function shortModelName(model: string | null | undefined): string {
  if (!model) return "";
  return model.replace(/\s*\([^)]*\)\s*$/, "").trim();
}

function bucketRank(id: string): number {
  const key = id.trim().toLowerCase();
  if (key === "gemini-5h" || key === "gemini-five-hour") return 0;
  if (key === "gemini-weekly") return 1;
  if (key === "3p-5h" || key === "3p-five-hour") return 2;
  if (key === "3p-weekly") return 3;
  return 10;
}

function bucketResetMs(bucket: AntigravityQuotaBucket): number | null {
  if (bucket.reset_at && !bucket.reset_at.startsWith("1970-01-01")) {
    const ms = msUntilReset({ used_pct: bucket.used_pct, reset_at: bucket.reset_at });
    if (ms !== null) return ms;
  }
  if (typeof bucket.reset_in_seconds === "number" && bucket.reset_in_seconds > 0) {
    return bucket.reset_in_seconds * 1000;
  }
  return null;
}

/** Combined right-hand tile: runtime mix + Antigravity quota + compact unattended toggle. */
export function ControlTile({
  agents,
  limits,
  agyLimits,
  readOnly,
}: {
  agents: OverviewAgent[];
  limits: ClaudeLimits | null;
  agyLimits?: AntigravityLimits | null;
  readOnly: boolean;
}) {
  const { t, i18n } = useTranslation("layout");
  const age = useAge();
  const duration = useDuration();
  const unattended = useUnattendedStore((state) => state.unattended);
  const saving = useUnattendedStore((state) => state.saving);
  const error = useUnattendedStore((state) => state.error);
  useEffect(() => {
    void useUnattendedStore.getState().refresh();
  }, []);

  const runtimes = useMemo(() => {
    const counts = new Map<string, number>();
    for (const agent of agents) {
      const key = (agent.runtime || "unknown").trim().toLowerCase();
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return [...counts.entries()].sort((a, b) => {
      if (b[1] !== a[1]) return b[1] - a[1];
      if (isPrimaryRuntime(a[0])) return -1;
      if (isPrimaryRuntime(b[0])) return 1;
      return a[0].localeCompare(b[0]);
    });
  }, [agents]);

  const total = agents.length;
  const hasAgy = runtimes.some(([rt]) => isPrimaryRuntime(rt));
  const hasClaude = runtimes.some(([rt]) => rt === "claude");
  const account = limits?.accounts[0];
  const freshClaude = hasClaude && account && !isStale(account.observed_at) ? account : null;
  const agyBuckets = (agyLimits?.buckets ?? [])
    .filter((bucket) => !bucket.disabled)
    .sort((a, b) => bucketRank(a.id) - bucketRank(b.id) || a.id.localeCompare(b.id));
  const agyStale = agyLimits?.observed_at ? isStale(agyLimits.observed_at) : false;
  const on = !!unattended?.enabled;

  return (
    <section
      className="flex min-w-0 flex-col gap-3.5 overflow-hidden px-[18px] py-4"
      data-overview-tile="control"
    >
      <div className="grid gap-3.5" data-overview-runtime-section>
        <div>
          <header className="flex min-w-0 items-baseline gap-2 text-xs">
            <h2 className="shrink-0 font-medium" data-overview-tile-title>
              {t("overview.tiles.runtime")}
            </h2>
            {total > 0 ? (
              <span className="ml-auto truncate" data-overview-tile-aside>
                {t("overview.tiles.runtimeTotal", { count: total })}
              </span>
            ) : null}
          </header>

          {total === 0 ? (
            <p className="mt-2.5 text-[12px]" data-overview-tile-empty>
              {t("overview.loading")}
            </p>
          ) : (
            <div className="mt-3 grid gap-2.5">
              <div
                className="flex h-1.5 w-full overflow-hidden rounded-full"
                data-overview-runtime-bar
              >
                {runtimes.map(([rt, count]) => (
                  <span
                    key={rt}
                    style={{ width: `${(count / total) * 100}%` }}
                    data-overview-runtime-seg={isPrimaryRuntime(rt) ? "primary" : "secondary"}
                  />
                ))}
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                {runtimes.map(([rt, count]) => (
                  <span
                    key={rt}
                    className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[12px]"
                    data-overview-runtime-pill={isPrimaryRuntime(rt) ? "primary" : "secondary"}
                  >
                    <i aria-hidden="true" data-overview-runtime-dot />
                    <span>{runtimeFullLabel(rt)}</span>
                    <b className="font-semibold">{count}</b>
                  </span>
                ))}
              </div>
            </div>
          )}
        </div>

        {hasAgy || agyBuckets.length > 0 ? (
          <div
            className="grid gap-2 pt-3"
            data-overview-control-divider
            data-agy-quota
            data-stale={agyStale ? "" : undefined}
          >
            <header className="flex min-w-0 items-baseline gap-2 text-xs">
              <h3 className="shrink-0 font-medium" data-overview-tile-title>
                {t("overview.tiles.agyQuota")}
              </h3>
              {agyLimits?.plan_tier || agyLimits?.model ? (
                <span
                  className="truncate rounded px-1.5 py-[1px] text-[10.5px] font-medium"
                  data-overview-runtime-tag="primary"
                >
                  {agyLimits.plan_tier || shortModelName(agyLimits.model)}
                </span>
              ) : null}
              {agyLimits?.observed_at ? (
                <span className="ml-auto truncate text-[11px]" data-overview-tile-aside>
                  {agyStale
                    ? t("overview.quota.stale", { age: age(agyLimits.observed_at) })
                    : t("overview.quota.updated", { age: age(agyLimits.observed_at) })}
                </span>
              ) : null}
            </header>

            {agyBuckets.length > 0 ? (
              <div
                className={agyBuckets.length > 1 ? "grid grid-cols-2 gap-x-3 gap-y-2.5" : "grid gap-2"}
              >
                {agyBuckets.map((bucket) => {
                  const tone = quotaTone(bucket.used_pct);
                  const leftPct = bucket.remaining_pct;
                  const resetMs = bucketResetMs(bucket);
                  return (
                    <div
                      key={bucket.id}
                      className="grid min-w-0 gap-1"
                      data-agy-bucket={bucket.id}
                      data-tone={tone}
                    >
                      <div className="flex items-baseline gap-1.5 text-[11.5px]">
                        <span className="truncate" data-agy-bucket-name>
                          {bucketLabel(bucket.id)}
                        </span>
                        <span className="ml-auto shrink-0 font-semibold" data-agy-bucket-pct>
                          {leftPct !== null
                            ? `${leftPct}%`
                            : bucket.remaining_amount !== null
                              ? String(bucket.remaining_amount)
                              : "—"}
                        </span>
                      </div>
                      {leftPct !== null ? (
                        <div className="h-1.5 w-full overflow-hidden rounded-full" data-agy-quota-track>
                          <span
                            className="block h-full rounded-full"
                            style={{ width: `${Math.min(100, Math.max(0, leftPct))}%` }}
                            data-agy-quota-fill
                          />
                        </div>
                      ) : null}
                      {resetMs !== null ? (
                        <p className="truncate text-[10.5px]" data-overview-tile-aside>
                          {resetMs === 0
                            ? t("overview.quota.reset")
                            : t("overview.quota.resetsIn", { time: duration(resetMs) })}
                        </p>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            ) : (
              <p className="text-[11.5px] leading-[1.5]" data-overview-tile-aside>
                {agyLimits?.configured
                  ? t("overview.tiles.agyQuotaWaiting")
                  : t("overview.tiles.agyQuotaNotConfigured")}
              </p>
            )}

            {freshClaude ? (
              <p className="pt-0.5 text-[11px]" data-overview-tile-aside>
                {t("overview.tiles.claudeQuotaCompact", {
                  five: usedPct(freshClaude.five_hour) ?? "—",
                  seven: usedPct(freshClaude.seven_day) ?? "—",
                })}
              </p>
            ) : null}
          </div>
        ) : freshClaude ? (
          <p className="text-[11.5px]" data-overview-tile-aside>
            {t("overview.tiles.claudeQuotaCompact", {
              five: usedPct(freshClaude.five_hour) ?? "—",
              seven: usedPct(freshClaude.seven_day) ?? "—",
            })}
          </p>
        ) : null}
      </div>

      <div className="pt-3.5" data-overview-control-divider data-unattended={on ? "on" : "off"}>
        <div className="flex items-center gap-2">
          <div className="min-w-0 flex-1">
            <div className="flex items-baseline gap-2">
              <h2 className="shrink-0 text-xs font-medium" data-overview-tile-title>
                {t("overview.unattended.label")}
              </h2>
              <span className="truncate text-[12px] font-medium" data-unattended-state>
                {on ? t("overview.tiles.on") : t("overview.tiles.off")}
                {on && unattended?.since
                  ? ` ${t("overview.unattended.since", { time: clock(unattended.since, i18n.language) })}`
                  : ""}
              </span>
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={on}
            aria-label={t("overview.unattended.label")}
            disabled={readOnly || saving || !unattended}
            onClick={() => void useUnattendedStore.getState().setEnabled(!on)}
            title={t("overview.unattended.hint")}
            className="shrink-0"
            data-unattended-switch
          >
            <span data-unattended-track aria-hidden="true">
              <span data-unattended-knob />
            </span>
          </button>
        </div>
        <p className="mt-2 text-[11.5px] leading-[1.55]" data-unattended-desc>
          {error
            ? t("overview.unattended.failed")
            : on
              ? t("overview.tiles.onDesc")
              : t("overview.tiles.offDesc")}
        </p>
      </div>
    </section>
  );
}

/** The instance-wide unattended switch, with what on and off mean in one sentence. */
export function UnattendedTile({ readOnly }: { readOnly: boolean }) {
  const { t, i18n } = useTranslation("layout");
  const unattended = useUnattendedStore((state) => state.unattended);
  const saving = useUnattendedStore((state) => state.saving);
  const error = useUnattendedStore((state) => state.error);
  useEffect(() => {
    void useUnattendedStore.getState().refresh();
  }, []);
  const on = !!unattended?.enabled;
  return (
    <Tile name="unattended" title={t("overview.unattended.label")}>
      <div data-unattended={on ? "on" : "off"} className="mt-3.5">
        <button
          type="button"
          role="switch"
          aria-checked={on}
          aria-label={t("overview.unattended.label")}
          disabled={readOnly || saving || !unattended}
          onClick={() => void useUnattendedStore.getState().setEnabled(!on)}
          title={t("overview.unattended.hint")}
          data-unattended-switch
        >
          <span data-unattended-track aria-hidden="true">
            <span data-unattended-knob />
          </span>
        </button>
        <p className="mt-3 text-[13px] font-medium" data-unattended-state>
          {on ? t("overview.tiles.on") : t("overview.tiles.off")}
          {on && unattended?.since
            ? ` ${t("overview.unattended.since", { time: clock(unattended.since, i18n.language) })}`
            : ""}
        </p>
        <p className="mt-0.5 text-[11.5px] leading-[1.55]" data-unattended-desc>
          {error
            ? t("overview.unattended.failed")
            : on
              ? t("overview.tiles.onDesc")
              : t("overview.tiles.offDesc")}
        </p>
      </div>
    </Tile>
  );
}
