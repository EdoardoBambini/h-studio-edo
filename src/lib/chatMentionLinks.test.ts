import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ChatMarkdown } from "../ChatMarkdown";
import { ChatReferenceProvider } from "../ChatReferences";
import { PAGE_CHAT_REFERENCES, extensionChatReference } from "./chatReferences";
import { hostPathHref, markdownPath, pathFromHref, validHostPath } from "./chatMentionLinks";

const skill = extensionChatReference({kind: "skill", id: "builtin:image-generation", name: "Image generation"});
function render(text: string, remote = false, targets = [skill]) {
  return renderToStaticMarkup(createElement(ChatReferenceProvider, {remote, enabled: false, targets, onNotify: () => {},
    children: createElement(ChatMarkdown, {text, onCopy: () => {}})}));
}
describe("explicit inline chat references", () => {
  it("leaves ordinary, formatted and code mentions unlinked even when a target exists", () => {
    const html = render("Open Extensions > Skills > Image generation. Vai su Extensions. Open Settings. **Settings** and `Settings`. **Image generation**. /tmp/test.txt and `~/Desktop/report.pdf`.");
    expect(html).not.toContain("chat-inline-reference");
    expect(html).not.toContain("<button");
    expect(html).toContain("<strong>Settings</strong>");
    expect(html).toContain("<code>Settings</code>");
    expect(html).toContain("/tmp/test.txt");
  });
  it("links only explicit Markdown destinations, regardless of ordinary name collisions", () => {
    const targets = [skill, {...skill, href: "hstudio://model/other"}];
    const html = render("**Image generation**. [Preferences](hstudio://page/settings). [Skill](hstudio://skill/builtin%3Aimage-generation). [Site](https://example.com/docs)", false, targets);
    expect(html.match(/class="chat-inline-reference"/g)).toHaveLength(3);
    expect(html.match(/<button/g)).toHaveLength(2);
    expect(html).toContain('data-icon="layers"');
    expect(html).toContain('data-icon="globe"');
    expect(html).toContain("<strong>Image generation</strong>");
  });
  it("keeps code and image alt text literal and never rewrites explicit links", () => {
    const html = render("```txt\nExtensions > Skills > Image generation\n/tmp/test.txt\n```\n\n[Extensions > Skills](https://example.com)\n\n![Extensions > Skills](https://example.com/image.png)");
    expect(html.match(/<button/g)).toHaveLength(1); // Copy code only.
    expect(html.match(/data-icon="globe"/g)).toHaveLength(1);
    expect(html).not.toContain('href="hstudio:');
  });
  it("keeps host references plain in chat sharing, with explicit web links and conversation artifacts unchanged", () => {
    const html = render("Extensions > Skills > Image generation. **Models**. [Settings](hstudio://page/settings). [File](/home/user/report.pdf). `/tmp/report.txt`. [Site](https://example.com)\n\n![Report](hstudio-artifact:12345678-1234-1234-1234-123456789abc)", true);
    expect(html).not.toContain('<button type="button" class="chat-inline-reference"');
    expect(html).not.toContain('href="hstudio:');
    expect(html).toContain('href="https://example.com/"');
    expect(html).toContain('data-icon="globe"');
    expect(html).toContain("chat-attachment-card");
  });
  it("rejects malformed internal URLs and credentials without fetching anything", () => {
    const html = render("[Bad](hstudio://page/not-allowed) [JS](javascript:alert%281%29) [Bad](hstudio://user:pass@page/settings) [Site](https://user:password@example.com)");
    expect(html).not.toContain("chat-inline-reference");
    expect(html).not.toContain("user:password");
    expect(html).not.toContain('href="');
  });
  it("keeps paragraphs, formatting and source text intact around explicit references", () => {
    const html = render("Before **Settings** after.\n\n[Documentation](https://example.com/docs)");
    expect(html).toContain("Before <strong>Settings</strong> after.");
    expect(html).toContain('data-icon="globe"');
    expect(html).not.toContain("<img");
  });
});
describe("host path link parsing", () => {
  it("round trips local POSIX, Windows and relative paths without using the browser file protocol", () => {
    for (const path of ["/Users/user/My folder/report.pdf", "~/Desktop/a.png", "C:\\Users\\User\\Desktop\\a.txt", "D:/models/a.gguf", "./src/main.ts", "src/main.ts", "README.md", "../report.txt"]) {
      expect(validHostPath(path)).toBe(true);
      expect(pathFromHref(hostPathHref(path))).toBe(path);
    }
    expect(markdownPath("file:///Users/user/My%20folder/report.pdf")).toBe("/Users/user/My folder/report.pdf");
    expect(markdownPath("file:///C:/Users/User/a.txt")).toBe("C:/Users/User/a.txt");
  });
  it("rejects arbitrary schemes, remote file URLs, control characters and malformed path URLs", () => {
    for (const href of ["hstudio://path?path=%00%2Ftmp", "hstudio://path?path=%2Ftmp&extra=x", "hstudio://path?path=%2Ftmp#x", "hstudio://user@path?path=%2Ftmp"]) expect(pathFromHref(href)).toBeUndefined();
    for (const href of ["file://example.com/private", "data:text/plain,bad", "javascript:alert(1)", "bareword"]) expect(markdownPath(href)).toBeUndefined();
    expect(validHostPath("/tmp/a\nb")).toBe(false);
    for (const text of ["gpt-4.1", "3.14", "v0.2.5"]) expect(validHostPath(text)).toBe(false);
    expect(PAGE_CHAT_REFERENCES.length).toBeGreaterThan(10);
  });
});
