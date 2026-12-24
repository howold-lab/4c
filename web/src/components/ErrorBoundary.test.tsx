// @vitest-environment happy-dom
import { act, lazy, Suspense, useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vite-plus/test";
import { ErrorBoundary } from "./ErrorBoundary";

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
afterEach(() => vi.restoreAllMocks());

it("puts a modal error over the application and lets the user retry", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  let failed = true;
  function Child() {
    if (failed) throw new Error("fixture modal failed");
    return <div>Recovered</div>;
  }
  await act(async () =>
    root.render(
      <ErrorBoundary overlay>
        <Child />
      </ErrorBoundary>,
    ),
  );
  const alert = host.querySelector<HTMLElement>('[role="alert"]');
  expect(alert?.classList.contains("fixed")).toBe(true);
  expect(alert?.textContent).toContain("fixture modal failed");
  failed = false;
  await act(async () => alert?.querySelector("button")?.click());
  expect(host.textContent).toContain("Recovered");
  await act(async () => root.unmount());
  host.remove();
});

it("invokes onReset so a failed React.lazy import can recover on retry, and lets onDismiss return to the page", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);

  let attempt = 0;
  const load = vi.fn(() => {
    attempt += 1;
    if (attempt === 1)
      return Promise.reject(new Error("Failed to fetch dynamically imported module"));
    return Promise.resolve({ default: () => <div>Lazy modal loaded</div> });
  });

  function Harness({ onDismiss }: { onDismiss?: () => void }) {
    const [retryKey, setRetryKey] = useState(0);
    const LazyModal = useMemo(() => {
      void retryKey;
      return lazy(load);
    }, [retryKey]);
    return (
      <ErrorBoundary overlay onReset={() => setRetryKey((k) => k + 1)} onDismiss={onDismiss}>
        <Suspense fallback={null}>
          <LazyModal />
        </Suspense>
      </ErrorBoundary>
    );
  }

  const onDismiss = vi.fn();
  await act(async () => root.render(<Harness onDismiss={onDismiss} />));
  const alert = host.querySelector<HTMLElement>('[role="alert"]');
  expect(alert?.textContent).toContain("Failed to fetch dynamically imported module");

  // 关闭按钮可让用户不刷新直接返回下层聊天。
  const buttons = Array.from(alert?.querySelectorAll("button") ?? []);
  expect(buttons.length).toBe(3);

  // 点击重试后触发 onReset 重建 lazy，重新拉取并恢复渲染。
  await act(async () => buttons[1]?.click());
  expect(load).toHaveBeenCalledTimes(2);
  expect(host.textContent).toContain("Lazy modal loaded");

  // 单独验证点击关闭会回调 onDismiss 并清掉错误覆层。
  attempt = 0;
  await act(async () => root.render(<Harness key="second" onDismiss={onDismiss} />));
  const secondAlert = host.querySelector<HTMLElement>('[role="alert"]');
  await act(async () => secondAlert?.querySelectorAll("button")[0]?.click());
  expect(onDismiss).toHaveBeenCalledTimes(1);

  await act(async () => root.unmount());
  host.remove();
});
