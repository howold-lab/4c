import { useEffect, useRef, useState, type ReactNode } from "react";
import { REVEAL_MS } from "./revealTiming";

/** 展开和收起走同一段路，内容不会突然出现或消失。 */
export function Reveal({
  open,
  appear = false,
  children,
}: {
  open: boolean;
  /** 首次出现时也展开。 */
  appear?: boolean;
  children: ReactNode;
}) {
  const [shown, setShown] = useState(open && !appear);
  const [mounted, setMounted] = useState(open);
  if (open && !mounted) setMounted(true);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (open) {
      // Lay out the closed state first, so there is something to open from.
      void box.current?.offsetHeight;
      setShown(true);
      return;
    }
    setShown(false);
    const timer = window.setTimeout(() => setMounted(false), REVEAL_MS);
    return () => window.clearTimeout(timer);
  }, [open]);
  if (!mounted) return null;
  return (
    <div
      ref={box}
      inert={!open}
      className={`grid transition-[grid-template-rows,opacity] duration-[220ms] ease-out motion-reduce:transition-none ${shown ? "grid-rows-[1fr] opacity-100" : "grid-rows-[0fr] opacity-0"}`}
    >
      <div className="min-h-0 min-w-0 overflow-hidden">{children}</div>
    </div>
  );
}
