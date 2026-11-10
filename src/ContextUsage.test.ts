import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ContextUsage } from "./ContextUsage";
import type { AgentUsage } from "./lib/agent";

const usage: AgentUsage = {
  requests: 4,
  promptTokens: 20270,
  completionTokens: 3117,
  lastPromptTokens: 1600,
  lastCompletionTokens: 448,
  lastUsageReported: true,
  reportedRequests: 4,
  unreportedRequests: 0,
  reasoningTokens: 300,
  cachedPromptTokens: 15348,
  lastRequestCompleted: true,
};
const render = (
  changes: Partial<{ usage: AgentUsage; context: number | null; autoContext: boolean; estimatedTokens: number | null }> = {}
) =>
  renderToStaticMarkup(
    createElement(ContextUsage, { context: 8192, usage, ...changes })
  );

describe("context usage", () => {
  it("fills the ring from the last input plus output and keeps the tooltip concise", () => {
    const html = render();
    expect(html).toContain(
      "Context used 25%\n2,048 / 8,192 tokens\nCompacts automatically"
    );
    expect(html).toContain('stroke-dasharray="100 100"');
    expect(html).toContain('stroke-dashoffset="75"');
    expect(html).toContain('aria-valuenow="2048"');
    expect(html).not.toContain("20,270");
    expect(html).not.toContain("15,348");
    expect(html).not.toContain("reserve");
    expect(html).not.toContain("estimate");
  });
  it("updates from live reasoning and response occupancy before final usage arrives", () => {
    const html = render({
      usage: {
        ...usage,
        requests: 0,
        lastUsageReported: false,
        currentContextTokens: 1024,
        currentContextEstimated: true,
        contextUsageCurrent: true,
      },
    });
    expect(html).toContain("Context used ~13%\n1,024 / 8,192 tokens");
    expect(html).toContain("Estimated");
    expect(html).toContain('stroke-dashoffset="87.5"');
    expect(html).toContain('aria-valuenow="1024"');
  });
  it("distinguishes a reported zero from an unavailable count", () => {
    const html = render({
      usage: { ...usage, currentContextTokens: 0, currentContextEstimated: false },
    });
    expect(html).toContain("Context used 0%\n0 / 8,192 tokens");
    expect(html).toContain('aria-valuenow="0"');
    expect(html).not.toContain("estimate");
    expect(html).not.toContain("unavailable");
  });
  it("shows a passive request estimate before loading a model and preserves actual usage when available", () => {
    const html = render({usage: {...usage, requests: 0, lastUsageReported: false}, estimatedTokens: 1024});
    expect(html).toContain("Context used ~13%\n1,024 / 8,192 tokens\nEstimated");
    expect(html).toContain('stroke-dashoffset="87.5"');
    expect(html).toContain('aria-valuenow="1024"');
    const reported = render({estimatedTokens: 4096});
    expect(reported).toContain("Context used 25%\n2,048 / 8,192 tokens");
    expect(reported).not.toContain("Estimated");
  });
  it("uses reported final usage after the live estimate is cleared", () => {
    const html = render({
      usage: {
        ...usage,
        currentContextTokens: undefined,
        currentContextEstimated: true,
      },
    });
    expect(html).toContain("Context used 25%\n2,048 / 8,192 tokens");
    expect(html).not.toContain("estimate");
  });
  it("does not substitute unknown provider usage or a new chat with fabricated progress", () => {
    for (const changes of [
      { lastUsageReported: false },
      { contextUsageCurrent: false },
      { requests: 0 },
      { lastCompletionTokens: undefined },
    ]) {
      const html = render({ usage: { ...usage, ...changes } });
      expect(html).toContain("No usage recorded yet");
      expect(html).toContain("Capacity: 8,192 tokens");
      expect(html).toContain('stroke-opacity="0"');
      expect(html).not.toContain("aria-valuenow=");
    }
  });
  it("keeps unknown context limits neutral", () => {
    const html = render({ context: null });
    expect(html).toContain("Context limit not reported\n2,048 tokens");
    expect(html).not.toContain("aria-valuemax=");
    expect(html).not.toContain("Compacts automatically");
    expect(html).toContain('stroke-opacity="0"');
  });
  it("explains Auto before allocation and reports actual usage once the model is loaded", () => {
    const pending = render({
      context: null, autoContext: true, usage: { ...usage, requests: 0 }, estimatedTokens: 1024,
    });
    expect(pending).toContain("Auto context (determined when loaded)\n1,024 tokens\nEstimated");
    expect(pending).not.toContain("Context limit not reported");
    expect(pending).not.toContain("Compacts automatically");
    expect(pending).not.toContain("aria-valuenow=");
    const loaded = render({ autoContext: true });
    expect(loaded).toContain("Context used 25%\n2,048 / 8,192 tokens\nCompacts automatically");
    expect(loaded).not.toContain("determined when loaded");
  });
  it("uses the latest request rather than accumulating previous inputs and cache hits", () => {
    const html = render({
      usage: { ...usage, lastPromptTokens: 5159, lastCompletionTokens: 312 },
    });
    expect(html).toContain(
      "Context used 67%\n5,471 / 8,192 tokens\nCompacts automatically"
    );
    expect(html).toContain('stroke-dashoffset="33.21533203125"');
    expect(html).not.toContain("97%");
  });
  it("keeps the arc inside its track if a provider reports usage beyond the configured limit", () => {
    const html = render({
      usage: { ...usage, lastPromptTokens: 10000, lastCompletionTokens: 0 },
    });
    expect(html).toContain("Context used 122%");
    expect(html).toContain('stroke-dashoffset="0"');
    expect(html).toContain('aria-valuenow="8192"');
  });
});
