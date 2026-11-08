import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { AppSnapshot } from "./lib/types";
import { RunnerControls } from "./RunnerControls";
import App from "./App";

vi.mock("./lib/bridge", async (original) => ({
  ...(await original<typeof import("./lib/bridge")>()),
  isNative: () => true,
}));

const runner = (state: string, active = false): AppSnapshot["runner"] => ({
  state,
  active,
  endpoint: "http://127.0.0.1:8082/v1",
  version: null,
  pid: null,
  latencyMs: null,
  error: null,
  runtimePath: null,
});
const controls = (state: string, active = false, busy = false) =>
  renderToStaticMarkup(
    createElement(RunnerControls, {
      runner: runner(state, active),
      service: null,
      native: true,
      busy,
    })
  );

describe("provider header", () => {
  it("keeps the app accessible without any installed service", () => {
    const html = renderToStaticMarkup(createElement(App));
    expect(html).toContain('aria-label="Main navigation"');
    expect(html).toContain('aria-label="Open provider control panel"');
    expect(html).not.toContain("Set up your provider");
    expect(html).not.toContain("Install provider service");
  });

  it("opens the control panel from the status without starting or stopping directly", () => {
    const html = controls("stopped");
    expect(html).toContain('aria-label="Provider controls"');
    expect(html).toContain('aria-label="Open provider control panel"');
    expect(html).not.toContain('aria-label="Refresh provider status"');
    expect(html).not.toContain("Stopped");
    expect(html.match(/<button/g)).toHaveLength(1);
    expect(html).toContain("runner-tag-action");
    expect(html).toContain("Provider stopped");
    expect(html).toContain("Control panel");
    expect(html).not.toContain("disabled");
    expect(controls("running", true)).toContain('aria-label="Open provider control panel"');
    expect(controls("running", true)).toContain("Provider online");
    expect(controls("running", true)).toContain("is-online");
    expect(controls("stopped")).not.toContain("is-online");
    expect(controls("stopped")).toContain("has-action-roll");
    expect(controls("running", true)).toContain("has-action-roll");
  });

  it("reports model lifecycle while keeping the panel accessible", () => {
    for (const [state, label] of [
      ["loaded", "Qwen Coder ready"],
      ["loading", "Loading Qwen Coder"],
      ["unloading", "Unloading Qwen Coder"],
      ["sleeping", "Provider online"],
      ["unloaded", "Provider online"],
    ]) {
      const html = renderToStaticMarkup(
        createElement(RunnerControls, {
          runner: runner(state === "loading" ? "loading" : "ready", true),
          service: null,
          native: true,
          models: [
            {
              id: "coder",
              name: "Qwen Coder",
              state,
              path: null,
              contextSize: null,
              sizeBytes: null,
            },
          ],
        })
      );
      expect(html).toContain(label);
      expect(html).toContain('aria-label="Open provider control panel"');
      expect(html).not.toContain('disabled=""');
      expect(html.includes("is-model-loaded")).toBe(state === "loaded");
    }
  });

  it("keeps the control panel accessible during provider transitions", () => {
    for (const [state, active, label] of [
      ["starting", false, "Starting"],
      ["starting", true, "Starting"],
      ["loading", true, "Loading"],
      ["stopping", true, "Stopping"],
    ] as const) {
      const html = controls(state, active);
      expect(html).toContain('aria-label="Open provider control panel"');
      expect(html).not.toContain('disabled=""');
      expect(html).toContain('aria-busy="true"');
      expect(html).toContain(label);
    }
    expect(
      renderToStaticMarkup(
        createElement(RunnerControls, {
          runner: runner("stopped"),
          service: { active: true },
          native: true,
          busy: true,
          operation: "starting",
        })
      )
    ).toContain("Starting");
    expect(controls("stopped", false, true)).toContain("Starting");
    expect(controls("running", true, true)).toContain("Stopping");
  });
});
