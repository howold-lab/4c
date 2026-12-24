// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
const uiState = vi.hoisted(() => ({
  errorMsg: "",
  showError: vi.fn((msg: string) => {
    uiState.errorMsg = msg;
  }),
  dismissError: vi.fn(() => {
    uiState.errorMsg = "";
  }),
}));
const groupState = vi.hoisted(() => ({
  groupDoc: null as {
    group_id: string;
    shared_group?: { handle: string; read_only: boolean };
  } | null,
  groups: [] as Array<{ group_id: string; shared?: { owner: boolean; read_only: boolean } }>,
}));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("../stores/useUIStore", () => ({ useUIStore: { getState: () => uiState } }));
vi.mock("../stores/useGroupStore", () => ({ useGroupStore: { getState: () => groupState } }));
import { AuthenticatedDownloadLink } from "./AuthenticatedDownloadLink";

describe("AuthenticatedDownloadLink", () => {
  let host: HTMLDivElement, root: ReturnType<typeof createRoot>;
  beforeEach(() => {
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    vi.useFakeTimers();
    uiState.errorMsg = "";
    uiState.showError.mockClear();
    uiState.dismissError.mockClear();
    groupState.groupDoc = null;
    groupState.groups = [];
    const proof = {
      frame_id: "one",
      target_instance_id: "B",
      target_device_id: "b",
      parent_origin: "https://a.test",
      expires_at: "2099-01-01T00:00:00Z",
      signature: "server-verified",
    };
    window.history.replaceState(null, "", `/ui/connect/?proof=${btoa(JSON.stringify(proof))}`);
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    host.remove();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
    window.history.replaceState(null, "", "/ui/");
  });
  const renderLink = async (href = "/api/v1/groups/g/blobs/file", download = "report.txt") => {
    await act(async () =>
      root.render(
        <AuthenticatedDownloadLink href={href} download={download}>
          Report
        </AuthenticatedDownloadLink>,
      ),
    );
    return host.querySelector("a")!;
  };
  const clickAnchor = async (anchor: HTMLAnchorElement) => {
    const event = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 });
    await act(async () => anchor.dispatchEvent(event));
    return event;
  };
  const click = async () => clickAnchor(await renderLink());

  it("uses the target cookie, creates a browser download and releases its Blob URL", async () => {
    const fetcher = vi.fn(async () => new Response("report"));
    vi.stubGlobal("fetch", fetcher);
    const create = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:http://localhost/report");
    const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const saved: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(
      function (this: HTMLAnchorElement) {
        saved.push(this.download);
      },
    );
    await click();
    expect(fetcher).toHaveBeenCalledWith(
      expect.any(URL),
      expect.objectContaining({ method: "GET", credentials: "same-origin", redirect: "error" }),
    );
    expect(create).toHaveBeenCalledOnce();
    expect(saved).toEqual(["report.txt"]);
    expect(host.querySelector("a")?.getAttribute("aria-busy")).toBeNull();
    await act(async () => vi.advanceTimersByTimeAsync(30000));
    expect(revoke).toHaveBeenCalledWith("blob:http://localhost/report");
  });
  it("reports an authorization failure without saving the error response as a file", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("denied", { status: 403 })),
    );
    const create = vi.spyOn(URL, "createObjectURL");
    await click();
    expect(create).not.toHaveBeenCalled();
    expect(uiState.showError).toHaveBeenCalledWith("connect.downloadFailed");
    expect(host.querySelector("a")?.getAttribute("aria-busy")).toBeNull();
  });
  it("aborts the target read when its workbench leaves", async () => {
    let signal: AbortSignal | undefined;
    vi.stubGlobal(
      "fetch",
      vi.fn((_url, init: RequestInit) => {
        signal = init.signal as AbortSignal;
        return new Promise((_resolve, reject) =>
          signal?.addEventListener("abort", () =>
            reject(new DOMException("Aborted", "AbortError")),
          ),
        );
      }),
    );
    await click();
    expect(signal?.aborted).toBe(false);
    await act(async () => root.render(null));
    expect(signal?.aborted).toBe(true);
    expect(uiState.showError).not.toHaveBeenCalled();
  });

  it("checks shared blobs with HEAD only on click and keeps native download without clearing unrelated errors", async () => {
    window.history.replaceState(null, "", "/ui/");
    groupState.groupDoc = { group_id: "g_s", shared_group: { handle: "bob", read_only: false } };
    uiState.errorMsg = "unrelated error";
    let finish: ((res: Response) => void) | undefined;
    const fetcher = vi.fn(() => new Promise<Response>((resolve) => (finish = resolve)));
    vi.stubGlobal("fetch", fetcher);
    const create = vi.spyOn(URL, "createObjectURL");
    const saved: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(
      function (this: HTMLAnchorElement) {
        saved.push(this.download);
      },
    );
    const anchor = await renderLink("/api/v1/groups/g_s/blobs/hash?download=true", "笔记.txt");
    expect(fetcher).not.toHaveBeenCalled();
    await clickAnchor(anchor);
    expect(fetcher).toHaveBeenCalledWith(
      expect.any(URL),
      expect.objectContaining({ method: "HEAD", credentials: "same-origin", redirect: "error" }),
    );
    expect(anchor.getAttribute("aria-busy")).toBe("true");
    await act(async () => finish?.(new Response(null, { status: 200 })));
    expect(create).not.toHaveBeenCalled();
    expect(saved).toEqual(["笔记.txt"]);
    expect(uiState.dismissError).not.toHaveBeenCalled();
  });

  it("rejects shared 404 without saving a file, lets the user retry, and clears only its own error", async () => {
    window.history.replaceState(null, "", "/ui/");
    groupState.groupDoc = { group_id: "g_s", shared_group: { handle: "bob", read_only: false } };
    const fetcher = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(new Response("missing", { status: 404 }))
      .mockResolvedValueOnce(new Response(null, { status: 200 }));
    vi.stubGlobal("fetch", fetcher);
    const saved: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(
      function (this: HTMLAnchorElement) {
        saved.push(this.download);
      },
    );
    const anchor = await renderLink("/api/v1/groups/g_s/blobs/hash?download=true", "笔记.txt");
    await clickAnchor(anchor);
    expect(saved).toEqual([]);
    expect(uiState.showError).toHaveBeenCalledWith("chat:attachmentNotOnDevice");
    await clickAnchor(anchor);
    expect(saved).toEqual(["笔记.txt"]);
    expect(uiState.dismissError).toHaveBeenCalledOnce();
  });

  it("keeps native link behavior untouched for non-shared groups", async () => {
    window.history.replaceState(null, "", "/ui/");
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    const event = await clickAnchor(
      await renderLink("/api/v1/groups/g_local/blobs/hash?download=true", "local.txt"),
    );
    expect(event.defaultPrevented).toBe(false);
    expect(fetcher).not.toHaveBeenCalled();
  });
});
