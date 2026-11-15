import { describe, expect, it } from "vitest";
import { TranscriptScrollIntent, transcriptInputTargetsEnd, transcriptWheelPixels } from "./transcriptScroll";

describe("transcript scroll ownership", () => {
  it("keeps following through streamed growth and measurement corrections", () => {
    const intent = new TranscriptScrollIntent();
    expect(intent.observeScroll(900)).toBe(true);
    expect(intent.observeScroll(0)).toBe(true);
    expect(intent.observeScroll(250)).toBe(true);
    expect(intent.mode).toBe("following");
  });

  it("keeps an explicit end jump active until measurements settle", () => {
    const intent = new TranscriptScrollIntent();
    intent.setFollowing(false);
    intent.beginJump();
    expect(intent.observeScroll(90000)).toBe(true);
    expect(intent.observeScroll(0)).toBe(true);
    expect(intent.observeScroll(1300)).toBe(true);
    expect(intent.mode).toBe("jumping");
    intent.finishJump();
    expect(intent.mode).toBe("following");
  });

  it("releases immediately on upward input and cannot be reattached by stale jump completion", () => {
    const intent = new TranscriptScrollIntent();
    intent.beginJump();
    intent.userScroll("backward");
    intent.finishJump();
    expect(intent.mode).toBe("reading");
    expect(intent.observeScroll(0)).toBe(false);
    expect(intent.observeScroll(24)).toBe(false);
  });

  it("resumes only when a forward user gesture reaches the real end", () => {
    const intent = new TranscriptScrollIntent();
    intent.userScroll("backward");
    intent.userScroll("forward");
    expect(intent.observeScroll(80)).toBe(false);
    expect(intent.observeScroll(24)).toBe(false);
    expect(intent.observeScroll(0)).toBe(true);
  });

  it("does not interpret a resize clamp at the end as user navigation", () => {
    const intent = new TranscriptScrollIntent();
    intent.setFollowing(false);
    expect(intent.observeScroll(0)).toBe(false);
    expect(intent.observeScroll(300)).toBe(false);
  });

  it("forgets a completed forward gesture before a later resize", () => {
    const intent = new TranscriptScrollIntent();
    intent.setFollowing(false);
    intent.userScroll("forward");
    expect(intent.observeScroll(20)).toBe(false);
    intent.endUserScroll();
    expect(intent.observeScroll(0)).toBe(false);
  });

  it("does not let a previous gesture's late scrollend consume the next input", () => {
    const intent = new TranscriptScrollIntent();
    intent.setFollowing(false);
    intent.userScroll("forward");
    intent.endUserScroll();
    expect(intent.observeScroll(0)).toBe(true);
  });

  it("discards forward intent when a touch gesture is cancelled for pinch or cancellation", () => {
    const intent = new TranscriptScrollIntent();
    intent.setFollowing(false);
    intent.userScroll("forward");
    intent.endUserScroll(true);
    expect(intent.observeScroll(0)).toBe(false);
  });

  it("can resume explicitly when sending a message", () => {
    const intent = new TranscriptScrollIntent();
    intent.userScroll("backward");
    intent.setFollowing(true);
    expect(intent.observeScroll(500)).toBe(true);
  });

  it("normalizes pixel, line and page wheel distances before evaluating the endpoint", () => {
    expect(transcriptWheelPixels(30, 0, 20, 600)).toBe(30);
    expect(transcriptWheelPixels(3, 1, 20, 600)).toBe(60);
    expect(transcriptWheelPixels(1, 2, 20, 600)).toBe(600);
    expect(transcriptInputTargetsEnd(880, 1600, 600, 30)).toBe(false);
    expect(transcriptInputTargetsEnd(880, 1600, 600, 120)).toBe(true);
  });

  it("preserves a forward endpoint intent when a chunk arrives before the scroll notification", () => {
    const intent = new TranscriptScrollIntent();
    intent.setFollowing(false);
    if (transcriptInputTargetsEnd(800, 1600, 600, 400)) intent.setFollowing(true);
    // The wheel targeted the then-current end at 1,000. New output raised it
    // before the browser delivered scroll; follow remains owned by that input.
    expect(intent.observeScroll(150)).toBe(true);
  });
});
