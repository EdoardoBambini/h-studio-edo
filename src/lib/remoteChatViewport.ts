/** The conversation occupies the visible frame at normal scale. Pinch zoom
 * magnifies that existing frame; it must never change the document geometry.
 * https://developer.chrome.com/blog/visual-viewport-api/
 */
export interface ChatViewportFrame { height: number; top: number }
export function chatViewportFrame(
  layoutHeight: number,
  viewport: { height: number; offsetTop: number; pageTop?: number; scale: number } | null,
  previous: ChatViewportFrame | null,
): ChatViewportFrame {
  if (viewport && Math.abs(viewport.scale - 1) > 0.0001) {
    return previous ?? {height: layoutHeight, top: 0};
  }
  const height = Math.max(1, Math.min(layoutHeight, viewport?.height || layoutHeight));
  // Safari may pan to reveal the caret. Follow that same coordinate frame once,
  // rather than adding keyboard padding and then letting Safari pan it again.
  const top = height < layoutHeight && viewport
    ? Math.max(0, viewport.pageTop ?? viewport.offsetTop) : 0;
  return {height, top};
}

/** Pairing is a normal scrolling form and does not use this conversation frame. */
export function observeRemoteChatViewport(): () => void {
  const root = document.documentElement;
  const viewport = window.visualViewport;
  let frame = 0;
  let bounds: ChatViewportFrame | null = null;
  const update = () => {
    frame = 0;
    bounds = chatViewportFrame(root.clientHeight || window.innerHeight, viewport, bounds);
    root.style.setProperty("--remote-chat-height", `${bounds.height}px`);
    root.style.setProperty("--remote-chat-top", `${bounds.top}px`);
  };
  const schedule = () => { if (!frame) frame = requestAnimationFrame(update); };
  update();
  viewport?.addEventListener("resize", schedule);
  viewport?.addEventListener("scroll", schedule);
  window.addEventListener("resize", schedule);
  window.addEventListener("scroll", schedule, {passive: true});
  return () => {
    cancelAnimationFrame(frame);
    viewport?.removeEventListener("resize", schedule);
    viewport?.removeEventListener("scroll", schedule);
    window.removeEventListener("resize", schedule);
    window.removeEventListener("scroll", schedule);
    root.style.removeProperty("--remote-chat-height");
    root.style.removeProperty("--remote-chat-top");
  };
}
