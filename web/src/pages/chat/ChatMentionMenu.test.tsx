// @vitest-environment happy-dom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vite-plus/test";
import { ChatMentionMenu } from "./ChatMentionMenu";
import { OpenComposerMenu } from "./ComposerMenu.fixtures";

it("shows one @ on selectors and keeps agent titles as given", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <OpenComposerMenu trigger="@">
          <ChatMentionMenu
            items={[
              { kind: "agent", value: "writer", label: "Builder" },
              { kind: "agent", value: "lead", label: "@lead" },
              { kind: "agent", value: "@all", label: "@all" },
              { kind: "agent", value: "@foreman", label: "@foreman" },
              { kind: "agent", value: "@peers", label: "@peers" },
            ]}
          />
        </OpenComposerMenu>,
      ),
    );
    const labels = [...document.querySelectorAll('[role="option"]')].map(
      (option) => option.textContent,
    );
    expect(labels).toEqual(["@Builder", "@@lead", "@all", "@foreman", "@peers"]);
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});
