import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import "./inboxMotion.css";

/*
 * 「待你答复」的动效：同一工作组的卡片叠成一摞，可展开成列表；处理完的卡片原地淡出，其余补位。
 * 只用 CSS transition 和 FLIP：每次布局变化先把卡片定在当前看到的位置，再交给 transition 走到
 * 新位置，所以动画随时可以被新的变化接过去，不会跳。系统要求减少动态效果时直接到位。
 */

// 与 inboxMotion.css 中的 --motion-duration-slow（300ms）保持一致。
const DURATION = 300;
const PEEK = 10; // 每层露出的高度
const DEPTH = 2; // 最多露出几层
const SHRINK = 0.04; // 每层缩小的比例
const BUBBLE_RADIUS = 16; // 裁口藏在顶卡气泡圆角之下
const OPEN_CLIP = "inset(-50% -50% -50% -50%)";
const CARD = "data-pending-inbox-card";
const SECTION = "data-pending-inbox-group";

type Box = {
  top: number;
  left: number;
  width: number;
  height: number;
  bubbleTop: number;
  bubbleBottom: number;
  originX: number;
};

type Pose = { y: number; scale: number; clip: string; opacity: number; under: boolean };

export function motionReduced(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return true;
  return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** 元素相对祖先的布局位置，不受 transform 影响。 */
function offsetWithin(el: HTMLElement, ancestor: HTMLElement) {
  let top = 0;
  let left = 0;
  let node: HTMLElement | null = el;
  while (node && node !== ancestor) {
    top += node.offsetTop;
    left += node.offsetLeft;
    node = node.offsetParent as HTMLElement | null;
  }
  return node === ancestor ? { top, left } : null;
}

function measure(card: HTMLElement): Box {
  const bubble = card.querySelector<HTMLElement>(".lcd-row-content");
  const at = bubble ? offsetWithin(bubble, card) : null;
  const height = card.offsetHeight;
  const width = card.offsetWidth;
  return {
    top: card.offsetTop,
    left: card.offsetLeft,
    width,
    height,
    bubbleTop: at && bubble ? at.top : 0,
    bubbleBottom: at && bubble ? at.top + bubble.offsetHeight : height,
    originX: at && bubble ? at.left + bubble.offsetWidth / 2 : width / 2,
  };
}

/** 叠起时，第 index 张卡片的气泡底边比顶卡错开 depth 层；比顶卡高出的部分裁在顶卡气泡后面。 */
function pose(index: number, boxes: Box[], stacked: boolean): Pose {
  if (!stacked || index === 0) return { y: 0, scale: 1, clip: OPEN_CLIP, opacity: 1, under: false };
  const top = boxes[0];
  const box = boxes[index];
  const depth = Math.min(index, DEPTH);
  const scale = 1 - depth * SHRINK;
  const y = top.top + top.bubbleBottom + depth * PEEK - (box.top + box.bubbleBottom);
  // 缩放以气泡底边为原点：把顶卡气泡上沿换算回这张卡片未缩放的坐标。
  const cut = top.top + top.bubbleTop + BUBBLE_RADIUS - box.top - y;
  const clipTop = box.bubbleBottom + (cut - box.bubbleBottom) / scale;
  return {
    y,
    scale,
    clip: `inset(${clipTop}px -50% -50% -50%)`,
    opacity: index > DEPTH ? 0 : 1,
    under: true,
  };
}

/** 当前看到的平移和缩放，包括还没走完的 transition。 */
function currentTransform(el: HTMLElement) {
  const value = getComputedStyle(el).transform;
  if (!value || value === "none" || typeof DOMMatrixReadOnly === "undefined")
    return { y: 0, scale: 1 };
  const matrix = new DOMMatrixReadOnly(value);
  return { y: matrix.m42, scale: matrix.a };
}

/** 离开的元素留一个不可交互的影子，原地淡出后移除。 */
function leaveAsGhost(
  el: HTMLElement,
  box: Pick<Box, "top" | "left" | "width">,
  host: HTMLElement,
) {
  for (const node of [el, ...el.querySelectorAll<HTMLElement>(`[${CARD}], [${SECTION}]`)]) {
    node.removeAttribute(CARD);
    node.removeAttribute(SECTION);
  }
  el.inert = true;
  el.setAttribute("aria-hidden", "true");
  el.classList.add("inbox-ghost");
  el.style.top = `${box.top}px`;
  el.style.left = `${box.left}px`;
  el.style.width = `${box.width}px`;
  host.append(el);
  void el.offsetHeight;
  el.style.opacity = "0";
  el.style.transform = `${el.style.transform || ""} translateY(-8px) scale(0.98)`.trim();
  window.setTimeout(() => el.remove(), DURATION + 60);
}

type Entry = { el: HTMLElement; box: Box };

/**
 * 一个工作组的卡片：多于一张时可叠成一摞。expanded 变化时只改目标，进行中的 transition 会从当前
 * 位置掉头；卡片增减时先按 FLIP 定住当前位置再走到新位置，处理掉的卡片原地淡出。
 */
export function useInboxStack(
  listRef: RefObject<HTMLElement | null>,
  ids: readonly string[],
  expanded: boolean,
) {
  const entries = useRef(new Map<string, Entry>());
  const lastHeight = useRef(0);
  const settleTimer = useRef(0);
  const stacked = !expanded && ids.length > 1;
  const idsKey = ids.join("\n");

  const arrange = useRef((_stacked: boolean) => {});
  arrange.current = (isStacked: boolean) => {
    const list = listRef.current;
    // 列表不在时（例如区块暂时没有卡片），旧位置作废，下次出现不再补位。
    if (!list) return entries.current.clear();
    const animate = !motionReduced();
    const cards = Array.from(list.children).filter((el): el is HTMLElement =>
      el.hasAttribute(CARD),
    );
    const boxes = cards.map(measure);
    const previous = entries.current;
    const next = new Map<string, Entry>();
    const poses = cards.map((_, index) => pose(index, boxes, isStacked));
    let frozen = false;

    cards.forEach((el, index) => {
      const id = el.getAttribute(CARD) ?? "";
      const before = previous.get(id);
      next.set(id, { el, box: boxes[index] });
      if (!animate) return;
      const settled = !el.style.clipPath;
      const moved = before && before.el === el ? before.box.top - boxes[index].top : 0;
      if (!before) {
        // 新来的卡片在自己的位置稍下方淡入。
        const target = poses[index];
        el.style.transition = "none";
        el.style.transform = `translateY(${target.y + 12}px) scale(${target.scale})`;
        el.style.clipPath = target.clip;
        el.style.opacity = "0";
        frozen = true;
      } else if (moved || settled) {
        // 定在当前看到的位置：布局已经变了，用平移把差值补回来。
        const style = getComputedStyle(el);
        const now = currentTransform(el);
        el.style.transition = "none";
        el.style.transform = `translateY(${now.y + moved}px) scale(${now.scale})`;
        el.style.clipPath =
          style.clipPath && style.clipPath !== "none" ? style.clipPath : OPEN_CLIP;
        el.style.opacity = style.opacity;
        frozen = true;
      }
    });

    if (animate) {
      for (const [id, { el, box }] of previous) {
        if (!next.has(id) && !el.isConnected) leaveAsGhost(el, box, list);
      }
    }
    entries.current = next;

    const depth = Math.min(cards.length - 1, DEPTH);
    const last = boxes[boxes.length - 1];
    const height = isStacked
      ? boxes[0].top + boxes[0].height + depth * PEEK
      : last
        ? last.top + last.height
        : 0;
    if (animate && !list.style.height) {
      list.style.height = `${lastHeight.current || list.offsetHeight}px`;
      frozen = true;
    }
    if (frozen) void list.offsetHeight;

    cards.forEach((el, index) => {
      const target = poses[index];
      const box = boxes[index];
      el.style.transition = "";
      el.style.transformOrigin = `${box.originX}px ${box.bubbleBottom}px`;
      el.style.transform = `translateY(${target.y}px) scale(${target.scale})`;
      el.style.clipPath = target.clip;
      el.style.opacity = String(target.opacity);
      el.style.zIndex = String(cards.length - index);
      el.style.setProperty(
        "--inbox-stack-peek",
        isStacked && index === 0 ? `${depth * PEEK}px` : "",
      );
      if (isStacked) el.dataset.inboxStack = target.under ? "under" : "top";
      else delete el.dataset.inboxStack;
    });
    list.toggleAttribute("data-inbox-moving", animate);
    list.style.height = `${height}px`;
    lastHeight.current = height;

    // 停稳后去掉展开卡片的行内变换和裁剪，免得影响卡片里的弹层；列表高度交还给内容。
    window.clearTimeout(settleTimer.current);
    const settle = () => {
      cards.forEach((el, index) => {
        if (poses[index].under || !el.isConnected) return;
        el.style.transform = "";
        el.style.clipPath = "";
        if (!isStacked) el.style.zIndex = "";
      });
      if (!isStacked) {
        list.style.height = "";
        list.removeAttribute("data-inbox-moving");
      }
    };
    if (animate) settleTimer.current = window.setTimeout(settle, DURATION + 40);
    else settle();
  };

  useLayoutEffect(() => {
    arrange.current(stacked);
  }, [idsKey, stacked]);

  // 叠着时卡片高度变了（例如答复框变高），跟着重新对齐；展开时只记下位置和高度供下次补位。
  useEffect(() => {
    const list = listRef.current;
    if (!list || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      if (list.querySelector(`:scope > [${CARD}][data-inbox-stack]`)) return arrange.current(true);
      if (list.style.height) return;
      for (const entry of entries.current.values())
        if (entry.el.isConnected) entry.box = measure(entry.el);
      lastHeight.current = list.offsetHeight;
    });
    for (const el of Array.from(list.children)) observer.observe(el);
    return () => observer.disconnect();
  }, [listRef, idsKey]);

  useEffect(() => () => window.clearTimeout(settleTimer.current), []);
}

/**
 * 整个工作组的卡片都处理完时，它的区块原地淡出，下面的区块滑上来补位；新出现的区块淡入。
 * 区块由各自的组件决定是否渲染，这里直接观察列中的子元素。
 */
export function useSectionFlip(columnRef: RefObject<HTMLElement | null>) {
  useEffect(() => {
    const column = columnRef.current;
    if (!column || typeof MutationObserver === "undefined") return;
    const tops = new WeakMap<Element, Pick<Box, "top" | "left" | "width">>();
    const remember = () => {
      for (const el of Array.from(column.children) as HTMLElement[]) {
        tops.set(el, { top: el.offsetTop, left: el.offsetLeft, width: el.offsetWidth });
      }
    };
    remember();
    const mutations = new MutationObserver((records) => {
      if (motionReduced()) return remember();
      for (const record of records) {
        for (const node of Array.from(record.removedNodes)) {
          const box = tops.get(node as Element);
          if (node instanceof HTMLElement && !node.isConnected && box && node.hasAttribute(SECTION))
            leaveAsGhost(node, box, column);
        }
      }
      for (const el of Array.from(column.children) as HTMLElement[]) {
        if (el.classList.contains("inbox-ghost")) continue;
        const before = tops.get(el);
        if (!before) {
          el.animate?.([{ opacity: 0 }, { opacity: 1 }], { duration: 200, easing: "ease-out" });
          continue;
        }
        const moved = before.top - el.offsetTop;
        if (moved)
          el.animate?.([{ transform: `translateY(${moved}px)` }, { transform: "translateY(0)" }], {
            duration: DURATION,
            easing: "cubic-bezier(0.2, 0, 0, 1)",
          });
      }
      remember();
    });
    mutations.observe(column, { childList: true });
    const sizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(remember);
    sizes?.observe(column);
    return () => {
      mutations.disconnect();
      sizes?.disconnect();
    };
  }, [columnRef]);
}
