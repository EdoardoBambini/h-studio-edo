import { describe, expect, it } from "vitest";
import { runnerControlState } from "./runnerControls";
import type { AppSnapshot } from "./types";

const runner = (state: string, active = false): AppSnapshot["runner"] => ({
  state,
  active,
  endpoint: "http://127.0.0.1:8082/v1",
  version: null,
  pid: null,
  latencyMs: null,
  error: state === "error" ? "The inference engine exited" : null,
  runtimePath: null,
});

describe("runner service controls", () => {
  it("keeps a live service stoppable after its inference engine fails", () => {
    expect(runnerControlState(runner("error"), { active: true })).toEqual({
      running: true,
      runnerReady: false,
      transitioning: false,
    });
  });

  it("keeps Stop available before a restarting service opens its control channel", () => {
    expect(runnerControlState(runner("stopped"), { active: true })).toEqual({
      running: true,
      runnerReady: false,
      transitioning: false,
    });
    expect(runnerControlState(null, { active: true }).running).toBe(true);
  });

  it("returns to Start only when both the service and engine have stopped", () => {
    expect(runnerControlState(runner("error"), { active: false }).running).toBe(false);
    expect(runnerControlState(runner("ready", true), { active: false }).running).toBe(true);
    expect(runnerControlState(runner("stopped"), { active: false }).running).toBe(false);
    expect(runnerControlState(runner("stopping", true), { active: true }).transitioning).toBe(true);
  });
});
