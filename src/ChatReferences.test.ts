import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { ChatReferenceProvider, useChatReferences } from "./ChatReferences";

function Probe({href}: {href: string}) {
  const context = useChatReferences();
  context.open(href);
  return createElement("span", {"data-target-count": context.targets.length, "data-session": context.sessionId, "data-remote": context.remote});
}
describe("chat reference context", () => {
  it("opens known desktop destinations and passes the current session to host path links", () => {
    const onOpen = vi.fn();
    const onNotify = vi.fn();
    const html = renderToStaticMarkup(createElement(ChatReferenceProvider, {children: createElement(Probe, {href: "hstudio://skill/builtin%3Aimage-generation"}), sessionId: "chat-1", enabled: false, onOpen, onNotify}));
    expect(onOpen).toHaveBeenCalledWith({kind: "skill", id: "builtin:image-generation"});
    expect(onNotify).not.toHaveBeenCalled();
    expect(html).toContain('data-session="chat-1"');
  });
  it("keeps host app references inactive in chat sharing", () => {
    const onOpen = vi.fn(); const onNotify = vi.fn();
    const html = renderToStaticMarkup(createElement(ChatReferenceProvider, {children: createElement(Probe, {href: "hstudio://page/memory"}), remote: true, enabled: false, onOpen, onNotify}));
    expect(onOpen).not.toHaveBeenCalled(); expect(onNotify).not.toHaveBeenCalled();
    expect(html).toContain('data-target-count="0"');
  });
  it("does not dispatch stale object IDs or unknown actions", () => {
    for (const href of ["hstudio://model/missing", "hstudio://page/unknown"]) {
      const onOpen = vi.fn(); const onNotify = vi.fn();
      renderToStaticMarkup(createElement(ChatReferenceProvider, {children: createElement(Probe, {href}), enabled: false, onOpen, onNotify}));
      expect(onOpen).not.toHaveBeenCalled(); expect(onNotify).toHaveBeenCalledOnce();
    }
  });
});
