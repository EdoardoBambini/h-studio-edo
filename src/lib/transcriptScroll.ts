export const TRANSCRIPT_END_TOLERANCE = 2;

export type TranscriptScrollMode = "following" | "reading" | "jumping";

export function transcriptWheelPixels(delta: number, mode: number, lineHeight: number, viewportHeight: number) {
  return delta * (mode === 1 ? lineHeight : mode === 2 ? viewportHeight : 1);
}

export function transcriptInputTargetsEnd(top: number, scrollHeight: number, viewportHeight: number, delta: number) {
  return delta > 0 && top + delta >= Math.max(0, scrollHeight - viewportHeight) - TRANSCRIPT_END_TOLERANCE;
}

// A nested code/tool scroller consumes its own input. Its movement must not
// change the transcript's follow mode, including at a contained scroll edge.
export function transcriptReceivesWheel(target: EventTarget | null, host: HTMLElement, delta: number) {
  let node = target instanceof Element ? target : null;
  while (node && node !== host) {
    if (node instanceof HTMLElement && node.scrollHeight > node.clientHeight && /auto|scroll/.test(getComputedStyle(node).overflowY)) {
      const style = getComputedStyle(node);
      if ((delta < 0 && node.scrollTop > 0) || (delta > 0 && node.scrollTop < node.scrollHeight - node.clientHeight) ||
        /contain|none/.test(style.overscrollBehaviorY)) return false;
    }
    node = node.parentElement;
  }
  return node === host;
}

// Layout and measurement can move scrollTop in either direction. Only user
// input relinquishes ownership; scroll notifications never cancel an end jump.
export class TranscriptScrollIntent {
  mode: TranscriptScrollMode = "following";
  private returningToEnd = false;
  private forwardScrollObserved = false;

  get following() { return this.mode !== "reading"; }

  setFollowing(following: boolean) {
    this.mode = following ? "following" : "reading";
    this.returningToEnd = false;
    this.forwardScrollObserved = false;
  }

  beginJump() {
    this.mode = "jumping";
    this.returningToEnd = false;
  }

  finishJump() {
    if (this.mode === "jumping") this.mode = "following";
  }

  userScroll(direction: "backward" | "forward") {
    if (direction === "backward") this.setFollowing(false);
    else {this.returningToEnd = true; this.forwardScrollObserved = false;}
  }

  endUserScroll(cancelled = false) {
    // An old gesture's scrollend can arrive after the next input but before
    // that input's first scroll event. It must not consume the new intent.
    if (cancelled || this.forwardScrollObserved) this.returningToEnd = false;
  }

  observeScroll(distanceFromEnd: number) {
    if (this.returningToEnd) this.forwardScrollObserved = true;
    if (this.mode === "reading" && this.returningToEnd && distanceFromEnd <= TRANSCRIPT_END_TOLERANCE)
      this.setFollowing(true);
    return this.following;
  }
}
