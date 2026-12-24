import { useEffect, useRef, useState } from "react";
import { REVEAL_MS } from "./revealTiming";

/** 刚离开列表的项多留一会儿，好让它收起。 */
export function useLingering<T>(items: T[], id: (item: T) => string) {
  const [kept, setKept] = useState<{ item: T; here: boolean }[]>([]);
  const signature = items.map(id).join("\n");
  const latest = useRef(items);
  latest.current = items;
  useEffect(() => {
    setKept((old) => {
      const here = new Set(latest.current.map(id));
      const next = latest.current.map((item) => ({ item, here: true }));
      old.forEach(({ item }, index) => {
        if (!here.has(id(item)))
          next.splice(Math.min(index, next.length), 0, { item, here: false });
      });
      return next;
    });
    const timer = window.setTimeout(
      () => setKept((old) => (old.every((entry) => entry.here) ? old : old.filter((e) => e.here))),
      REVEAL_MS,
    );
    return () => window.clearTimeout(timer);
    // oxlint-disable-next-line react-hooks/exhaustive-deps
  }, [signature]);
  const fresh = new Map(items.map((item) => [id(item), item]));
  return kept.map(({ item, here }) => ({ item: fresh.get(id(item)) ?? item, here }));
}
