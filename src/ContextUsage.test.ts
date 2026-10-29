import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ContextUsage } from "./ContextUsage";
import type { AgentEstimate, AgentUsage } from "./lib/agent";

const estimate = {
  requestTokens: 2048,
  totalOverheadTokens: 1024,
  conversationTokens: 1024,
  exact: true,
} as AgentEstimate;
const usage: AgentUsage = {
  requests: 2,
  promptTokens: 2000,
  completionTokens: 100,
  lastPromptTokens: 1200,
  lastUsageReported: true,
  reportedRequests: 2,
  unreportedRequests: 0,
  reasoningTokens: 30,
  cachedPromptTokens: 500,
  lastRequestCompleted: true,
};
const render = (
  changes: Partial<{
    estimate: AgentEstimate;
    usage: AgentUsage;
    draft: string;
    context: number | null;
  }> = {}
) =>
  renderToStaticMarkup(
    createElement(ContextUsage, {
      context: 8192,
      estimate,
      usage,
      draft: "",
      ...changes,
    })
  );
describe("chat context and reported usage", () => {
  it("shows exact tokenizer counts and keeps reasoning/cache inside their reported totals", () => {
    const html = render();
    expect(html).toContain("Next request: 2,048 (25%)");
    expect(html).toContain("Reported input in this chat: 2,000 tokens");
    expect(html).toContain("Reported output in this chat: 100 tokens");
    expect(html).toContain("Reasoning: 30 tokens (included in output)");
    expect(html).toContain("Cached input: 500 tokens (included in input)");
    expect(html).not.toContain("Totals may be incomplete");
  });
  it("marks the next request as estimated as soon as an un-tokenized draft is added", () => {
    const html = render({ draft: "你好" });
    expect(html).toContain("Estimated next request: ≈2,050");
    expect(html).not.toContain("Next request: 2,050");
  });
  it("does not turn missing or interrupted provider usage into an exact zero", () => {
    const html = render({
      usage: {
        ...usage,
        lastUsageReported: false,
        unreportedRequests: 1,
        lastRequestCompleted: false,
      },
      context: null,
    });
    expect(html).toContain("Last input: not reported by the provider");
    expect(html).toContain("Totals may be incomplete");
    expect(html).toContain("last request ended before completion");
    expect(html).toContain("Context limit unavailable");
    expect(html).not.toContain('aria-valuemax="0"');
  });
});
