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
      onToggle: () => {},
    })
  );

describe("provider header", () => {
  it("keeps the app accessible without any installed service", () => {
    const html = renderToStaticMarkup(createElement(App));
    expect(html).toContain('aria-label="Main navigation"');
    expect(html).toContain('aria-label="Start provider"');
    expect(html).not.toContain("Set up your provider");
    expect(html).not.toContain("Install provider service");
  });

  it("uses the status itself as the only provider action", () => {
    const html = controls("stopped");
    expect(html).toContain('aria-label="Provider controls"');
    expect(html).toContain('aria-label="Start provider"');
    expect(html).not.toContain('aria-label="Refresh provider status"');
    expect(html).not.toContain("Stopped");
    expect(html.match(/<button/g)).toHaveLength(1);
    expect(html).toContain("runner-tag-action");
    expect(html).toContain("Start provider");
    expect(html).not.toContain("disabled");
    expect(controls("running", true)).toContain('aria-label="Stop provider"');
    expect(controls("running", true)).toContain("Provider online");
    expect(controls("running", true)).toContain("is-online");
    expect(controls("stopped")).not.toContain("is-online");
    expect(controls("stopped")).not.toContain("has-action-roll");
    expect(controls("running", true)).toContain("has-action-roll");
  });

  it("reports model lifecycle without disabling stop or treating sleeping as loaded", () => {
    for (const [state, label] of [
      ["loaded", "Qwen Coder loaded"],
      ["loading", "Loading Qwen Coder"],
      ["unloading", "Unloading Qwen Coder"],
      ["sleeping", "Provider online"],
      ["unloaded", "Provider online"],
    ]) {
      const html = renderToStaticMarkup(
        createElement(RunnerControls, {
          runner: runner("ready", true),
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
          onToggle: () => {},
        })
      );
      expect(html).toContain(label);
      expect(html).toContain('aria-label="Stop provider"');
      expect(html).not.toContain('disabled=""');
      expect(html.includes("is-model-loaded")).toBe(state === "loaded");
    }
  });

  it("shows unavailable transition actions instead of another start", () => {
    for (const [state, active, label] of [
      ["starting", false, "Starting"],
      ["starting", true, "Starting"],
      ["loading", true, "Loading"],
      ["stopping", true, "Stopping"],
    ] as const) {
      const html = controls(state, active);
      expect(html).toContain(`aria-label="${label} provider"`);
      expect(html).toMatch(/disabled=""[^>]*aria-label=/);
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
          onToggle: () => {},
        })
      )
    ).toContain("Starting");
    expect(controls("stopped", false, true)).toContain("Starting");
    expect(controls("running", true, true)).toContain("Stopping");
  });
});
