import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ChatTranscript } from "./ChatTranscript";
import type { AgentSession } from "./lib/agent";
const session = (status: string): AgentSession =>
  ({
    id: "chat",
    status,
    messages: [
      {
        id: "u",
        role: "user",
        content: "Check files",
        turnStartedAtMs: 1,
        turnDurationMs: 12000,
      },
      {
        id: "a",
        role: "assistant",
        content: "Checking files.",
        toolCalls: [
          { id: "c", name: "shell", arguments: '{"command":"npm test"}' },
        ],
      },
      {
        id: "t",
        role: "tool",
        toolCallId: "c",
        toolName: "shell",
        content: '{"exitCode":1,"stderr":"Test failed"}',
      },
      { id: "f", role: "assistant", content: "## Final answer" },
    ],
  } as AgentSession);
describe("compact work transcript", () => {
  it("closes completed work and leaves the final Markdown answer outside it", () => {
    const html = renderToStaticMarkup(
      createElement(ChatTranscript, {
        session: session("idle"),
        workingLabel: "Working",
        onCopy: () => {},
      })
    );
    expect(html).toContain('agent-turn-work" data-expanded="false"');
    expect(html).toContain("Worked for 12s");
    expect(html).toContain("agent-turn-final has-work");
    expect(html).toContain("<h2>Final answer</h2>");
    expect((html.match(/agent-tool-step/g) || []).length).toBe(1);
    expect(html).toContain("Shell failed");
  });
  it("does not present partial error/cancelled text as a final answer", () => {
    for (const status of ["cancelled", "error", "interrupted"]) {
      const html = renderToStaticMarkup(
        createElement(ChatTranscript, {
          session: session(status),
          workingLabel: "Working",
          onCopy: () => {},
        })
      );
      expect(html).not.toContain('class="agent-turn-final');
      expect(html).not.toContain("Worked for");
    }
  });
  it("keeps an approval outside the collapsible work region", () => {
    const html = renderToStaticMarkup(
      createElement(
        ChatTranscript,
        {
          session: session("approval"),
          workingLabel: "Waiting for approval",
          onCopy: () => {},
        },
        createElement("section", { "data-approval": "visible" }, "Allow once")
      )
    );
    expect(html).toMatch(
      /<\/div><\/div><\/div><\/div><section data-approval="visible">Allow once<\/section>/
    );
  });
});
