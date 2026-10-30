import { describe, expect, it } from "vitest";
import {
  agentIsWorking,
  toolEventLabel,
  contextOccupancy,
  contextSummaryText,
  verifyPermissionChange,
  type AgentSession,
  type AgentUsage,
  approvalPreview,
  safeExternalUrl,
  sessionLabel,
} from "./agent";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { ApprovalContent, Markdown } from "../Harness";

describe("integrated agent controls", () => {
  it("keeps approval waits active so cancellation remains available", () => {
    for (const status of ["running", "approval"])
      expect(agentIsWorking(status)).toBe(true);
    for (const status of [
      "idle",
      "cancelled",
      "interrupted",
      "error",
      undefined,
    ])
      expect(agentIsWorking(status)).toBe(false);
  });
  it("does not turn model-supplied links into executable WebView navigation", () => {
    for (const link of [
      "javascript:alert(1)",
      "data:text/html,bad",
      "file:///etc/passwd",
      "https://user:secret@example.com",
    ])
      expect(safeExternalUrl(link)).toBeNull();
    expect(safeExternalUrl("https://example.com/docs?q=tools")).toBe(
      "https://example.com/docs?q=tools"
    );
  });
  it("renders model HTML as escaped text and protects external links", () => {
    const html = renderToStaticMarkup(
      createElement(Markdown, {
        text: "<img src=x onerror=alert(1)>\n\n[Source](https://example.com)\n\n```html\n<script>bad()</script>\n```",
        onCopy: () => {},
      })
    );
    expect(html).toContain("&lt;img");
    expect(html.replace(/<[^>]*>/g, "")).toContain("&lt;script&gt;");
    expect(html).not.toContain("<script>");
    expect(html).toContain('rel="noopener noreferrer"');
    expect(html).toContain("Copy");
  });
  it("uses only the structured tool name for live status", () => {
    expect(
      toolEventLabel(
        JSON.stringify({
          id: "call1",
          name: "read_file",
          arguments: { path: "/private/file" },
        })
      )
    ).toBe("Read file");
    expect(toolEventLabel("shell")).toBe("Shell");
    expect(toolEventLabel("{incomplete")).toBe("Using a tool");
  });
  it("keeps exact approval arguments and handles project paths on all targets", () => {
    const approval = {
      id: "approval",
      toolName: "shell",
      arguments: { command: "printf 'hello'\ngit status" },
      explanation: "Review",
    };
    expect(JSON.parse(approvalPreview(approval))).toEqual(approval.arguments);
    expect(sessionLabel({ projectDirectory: "C:\\Users\\name\\project" })).toBe(
      "project"
    );
    expect(sessionLabel({ projectDirectory: "/home/name/project" })).toBe(
      "project"
    );
    expect(sessionLabel({ projectDirectory: "" })).toBe("No project");
  });
  it("shows the working directory as well as the exact command being approved", () => {
    const html = renderToStaticMarkup(
      createElement(ApprovalContent, {
        approval: {
          id: "outside-project",
          toolName: "shell",
          arguments: {
            command: "printf '<changed>' > ../result.txt",
            workingDirectory: "/home/user/project",
          },
          explanation: "This command needs broader access.",
        },
      })
    );
    expect(html).toContain("Working directory");
    expect(html).toContain("/home/user/project");
    expect(html).toContain("&lt;changed&gt;");
    expect(html).toContain("../result.txt");
  });
});

describe("chat state acknowledgement and context", () => {
  it("extracts the display summary only from the recognized checkpoint format", () => {
    expect(contextSummaryText(JSON.stringify({
      format: "llama-deck-checkpoint-v1",
      summary: "## Progress\nConfirmed result",
      latestUserTask: {content: "Original request"},
      toolState: [{result: "Internal ledger"}],
    }))).toBe("## Progress\nConfirmed result");
    expect(contextSummaryText(JSON.stringify({format: "llama-deck-checkpoint-v1", summary: ""}))).toBe("");
  });
  it("preserves legacy extracts and malformed or unrelated JSON unchanged", () => {
    for (const summary of [
      "user: Finish the task\nassistant: Working",
      "{incomplete",
      "null",
      "[]",
      JSON.stringify({summary: "Unrelated JSON"}),
      JSON.stringify({format: "other-format", summary: "Unrecognized"}),
      JSON.stringify({format: "llama-deck-checkpoint-v1", summary: {text: "Malformed"}}),
    ]) expect(contextSummaryText(summary)).toBe(summary);
  });
  it("rejects a native process that ignores the permission change", () => {
    const saved = { config: { permissionMode: "ask" } } as AgentSession;
    expect(() => verifyPermissionChange(saved, "fullAccess")).toThrow(
      "Rebuild and restart"
    );
    saved.config.permissionMode = "fullAccess";
    expect(() => verifyPermissionChange(saved, "fullAccess")).not.toThrow();
  });
  it("uses live occupancy before the first request finishes and identifies estimates", () => {
    const usage: AgentUsage = {
      requests: 0,
      promptTokens: 0,
      completionTokens: 0,
      lastPromptTokens: 0,
      lastUsageReported: false,
      currentContextTokens: 250,
      currentContextEstimated: true,
      contextUsageCurrent: true,
    };
    expect(contextOccupancy(1000, usage)).toEqual({
      tokens: 250,
      estimated: true,
      fraction: 0.25,
    });
    expect(
      contextOccupancy(1000, {
        ...usage,
        currentContextTokens: 0,
        currentContextEstimated: false,
      })
    ).toEqual({ tokens: 0, estimated: false, fraction: 0 });
    expect(
      contextOccupancy(1000, {
        ...usage,
        currentContextEstimated: undefined,
      }).estimated
    ).toBe(true);
    expect(
      contextOccupancy(1000, {
        ...usage,
        contextUsageCurrent: false,
      })
    ).toEqual({ tokens: null, estimated: false, fraction: null });
  });
  it("rejects malformed live occupancy and keeps absent final usage unknown", () => {
    const usage: AgentUsage = {
      requests: 1,
      promptTokens: 0,
      completionTokens: 0,
      lastPromptTokens: 0,
      lastCompletionTokens: 0,
      lastUsageReported: false,
    };
    for (const currentContextTokens of [
      undefined,
      NaN,
      -1,
      Infinity,
      1.5,
      Number.MAX_SAFE_INTEGER + 1,
    ]) {
      expect(contextOccupancy(1000, { ...usage, currentContextTokens })).toEqual({
        tokens: null,
        estimated: false,
        fraction: null,
      });
    }
  });
  it("falls back to passive estimates after model changes without inventing a context limit", () => {
    const usage = {requests: 1, lastPromptTokens: 100, lastCompletionTokens: 50,
      lastUsageReported: true, contextUsageCurrent: false, currentContextTokens: 150} as AgentUsage;
    expect(contextOccupancy(1000, usage, 250)).toEqual({tokens: 250, estimated: true, fraction: 0.25});
    expect(contextOccupancy(null, usage, 250)).toEqual({tokens: 250, estimated: true, fraction: null});
    for (const invalid of [null, undefined, NaN, Infinity, -1, 1.5])
      expect(contextOccupancy(1000, usage, invalid)).toEqual({tokens: null, estimated: false, fraction: null});
  });
  it("uses actual last-request totals without double-counting cache or reasoning", () => {
    const usage = {
      requests: 4,
      lastUsageReported: true,
      lastPromptTokens: 250,
      lastCompletionTokens: 50,
      promptTokens: 10000,
      completionTokens: 2000,
      cachedPromptTokens: 8000,
      reasoningTokens: 1000,
    } as AgentUsage;
    expect(contextOccupancy(1000, usage)).toEqual({
      tokens: 300,
      estimated: false,
      fraction: 0.3,
    });
    expect(
      contextOccupancy(1000, {
        ...usage,
        currentContextTokens: 500,
        currentContextEstimated: true,
      })
    ).toEqual({ tokens: 500, estimated: true, fraction: 0.5 });
    expect(contextOccupancy(null, usage)).toEqual({
      tokens: 300,
      estimated: false,
      fraction: null,
    });
    expect(
      contextOccupancy(1000, { ...usage, lastUsageReported: false })
    ).toEqual({ tokens: null, estimated: false, fraction: null });
    expect(
      contextOccupancy(1000, { ...usage, contextUsageCurrent: false })
    ).toEqual({ tokens: null, estimated: false, fraction: null });
    expect(contextOccupancy(1000, { ...usage, lastPromptTokens: NaN })).toEqual(
      { tokens: null, estimated: false, fraction: null }
    );
    expect(
      contextOccupancy(1000, { ...usage, lastCompletionTokens: -1 })
    ).toEqual({ tokens: null, estimated: false, fraction: null });
  });
});
