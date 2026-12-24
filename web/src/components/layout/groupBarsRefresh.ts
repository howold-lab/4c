import { useCallback, useEffect, useState, useSyncExternalStore, type RefObject } from "react";

/**
 * The sidebar's bars for Groups that are not open read their members on one shared beat, not
 * one timer per Group. A beat is skipped while the page is hidden, and coming back into view
 * counts as one at once. Reads run at most READ_CONCURRENCY at a time, so a long Group list
 * never sends a burst to the daemon.
 */
let beat = 0;
let timer: number | undefined;
const listeners = new Set<() => void>();
const READ_CONCURRENCY = 2;

function emit() {
  beat += 1;
  listeners.forEach((listener) => listener());
}

function onVisibility() {
  if (document.visibilityState === "visible") emit();
}

function subscribe(intervalMs: number) {
  return (listener: () => void) => {
    listeners.add(listener);
    if (listeners.size === 1) {
      timer = window.setInterval(() => {
        if (document.visibilityState !== "hidden") emit();
      }, intervalMs);
      document.addEventListener("visibilitychange", onVisibility);
    }
    return () => {
      listeners.delete(listener);
      if (listeners.size === 0) {
        window.clearInterval(timer);
        timer = undefined;
        document.removeEventListener("visibilitychange", onVisibility);
      }
    };
  };
}

const subscribers = new Map<number, (listener: () => void) => () => void>();

/** The shared beat, or a constant 0 while `enabled` is false. */
export function useGroupBarsBeat(intervalMs: number, enabled: boolean): number {
  let subscribeAt = subscribers.get(intervalMs);
  if (!subscribeAt) {
    subscribeAt = subscribe(intervalMs);
    subscribers.set(intervalMs, subscribeAt);
  }
  const value = useSyncExternalStore(
    enabled ? subscribeAt : noSubscribe,
    () => (enabled ? beat : 0),
    () => 0,
  );
  return value;
}

function noSubscribe() {
  return () => undefined;
}

/** Whether the element is on screen; a browser without IntersectionObserver counts as yes. */
export function useInView(ref: RefObject<Element | null>): boolean {
  const [inView, setInView] = useState(true);
  useEffect(() => {
    const element = ref.current;
    if (!element || typeof IntersectionObserver !== "function") return;
    const observer = new IntersectionObserver((entries) => {
      const entry = entries[entries.length - 1];
      if (entry) setInView(entry.isIntersecting);
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);
  return inView;
}

let active = 0;
const waiting: Array<() => void> = [];

/** Runs `read` when fewer than READ_CONCURRENCY reads are running. */
export function limitRead<T>(read: () => Promise<T>): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const start = () => {
      active += 1;
      read()
        .then(resolve, reject)
        .finally(() => {
          active -= 1;
          waiting.shift()?.();
        });
    };
    if (active < READ_CONCURRENCY) start();
    else waiting.push(start);
  });
}

/**
 * A member of a Group started or finished work: the global stream says so for every Group,
 * so a Group that is not open reads its members again at once instead of at the next beat,
 * which a short turn can fall between. Events that come together make one read.
 */
export const GROUP_ACTIVITY_SETTLE_MS = 400;
const activityCount = new Map<string, number>();
const activityListeners = new Map<string, Set<() => void>>();
const activityTimers = new Map<string, number>();

export function noteGroupActivity(groupId: string): void {
  const gid = String(groupId || "").trim();
  if (!gid || activityTimers.has(gid) || !activityListeners.get(gid)?.size) return;
  activityTimers.set(
    gid,
    window.setTimeout(() => {
      activityTimers.delete(gid);
      activityCount.set(gid, (activityCount.get(gid) ?? 0) + 1);
      activityListeners.get(gid)?.forEach((listener) => listener());
    }, GROUP_ACTIVITY_SETTLE_MS),
  );
}

/** How many times the Group's members changed work, or a constant 0 while `enabled` is false. */
export function useGroupActivity(groupId: string, enabled: boolean): number {
  const gid = String(groupId || "").trim();
  const subscribeActivity = useCallback(
    (listener: () => void) => {
      let listeners = activityListeners.get(gid);
      if (!listeners) {
        listeners = new Set();
        activityListeners.set(gid, listeners);
      }
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
        // Nothing is kept for a Group no bar watches any more.
        if (listeners.size === 0) {
          activityListeners.delete(gid);
          activityCount.delete(gid);
          window.clearTimeout(activityTimers.get(gid));
          activityTimers.delete(gid);
        }
      };
    },
    [gid],
  );
  return useSyncExternalStore(
    enabled && gid ? subscribeActivity : noSubscribe,
    () => (enabled ? (activityCount.get(gid) ?? 0) : 0),
    () => 0,
  );
}

/** Test hook: forget queued reads, the beat and the activity counts. */
export function resetGroupBarsRefreshForTests() {
  beat = 0;
  active = 0;
  waiting.length = 0;
  activityTimers.forEach((timer) => window.clearTimeout(timer));
  activityTimers.clear();
  activityCount.clear();
}
