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
  it("fits the visible area, with no reserved gap under the page", () => {
    expect(chatViewportFrame(844, {height: 500, offsetTop: 0, scale: 1}, null)).toEqual({height: 500, top: 0});
    expect(chatViewportFrame(844, {height: 844, offsetTop: 0, scale: 1}, {height: 500, top: 0})).toEqual({height: 844, top: 0});
  });
  it("keeps the header and composer in view when Safari pans to the caret", () => {
    const frame = chatViewportFrame(844, {height: 500, offsetTop: 120, scale: 1}, null);
    expect(frame).toEqual({height: 500, top: 120});
    expect(frame.height + frame.top - 120).toBe(500);
    expect(chatViewportFrame(844, {height: 500, offsetTop: 120, pageTop: 160, scale: 1}, null)).toEqual({height: 500, top: 160});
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
