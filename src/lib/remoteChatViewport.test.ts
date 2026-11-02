import { describe, expect, it } from "vitest";
import { chatViewportFrame } from "./remoteChatViewport";

describe("remote chat viewport", () => {
  it("keeps document geometry unchanged throughout pinch zoom and pan", () => {
    const original = {height: 844, top: 0};
    for (const scale of [1.005, 1.5, 2, 3])
      expect(chatViewportFrame(844, {height: 844 / scale, offsetTop: 100, scale}, original)).toBe(original);
  });
  it("keeps a keyboard-open frame unchanged when pinch zooming", () => {
    const previous = {height: 500, top: 120};
    expect(chatViewportFrame(844, {height: 250, offsetTop: 200, scale: 2}, previous)).toBe(previous);
  });
  it("keeps the whole page in its layout frame when the keyboard opens", () => {
    expect(chatViewportFrame(844, {height: 500, offsetTop: 0, scale: 1}, null)).toEqual({height: 844, top: 0});
  });
  it("lets Safari pan the page without pinning the header to the visible screen", () => {
    expect(chatViewportFrame(844, {height: 500, offsetTop: 120, scale: 1}, null)).toEqual({height: 844, top: 0});
    expect(chatViewportFrame(844, {height: 500, offsetTop: 120, pageTop: 160, scale: 1}, null)).toEqual({height: 844, top: 0});
  });
  it("supports native resizes-content without compensating twice", () => {
    expect(chatViewportFrame(500, {height: 500, offsetTop: 0, scale: 1}, null)).toEqual({height: 500, top: 0});
  });
  it("clears a stale keyboard offset after dismissal", () => {
    expect(chatViewportFrame(844, {height: 844, offsetTop: 120, scale: 1}, {height: 500, top: 120})).toEqual({height: 844, top: 0});
  });
  it("handles no visual viewport and a page opened already zoomed", () => {
    expect(chatViewportFrame(844, null, null)).toEqual({height: 844, top: 0});
    expect(chatViewportFrame(844, {height: 422, offsetTop: 50, scale: 2}, null)).toEqual({height: 844, top: 0});
  });
});
