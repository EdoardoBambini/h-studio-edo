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
  it("places actual sent dates beside the user and response copy controls", () => {
    const chat = session("idle");
    const userDate = new Date("2026-10-29T17:38:03.000Z");
    const replyDate = new Date("2026-10-29T17:38:15.000Z");
    chat.messages[0].createdAtMs = userDate.getTime();
    chat.messages[3].createdAtMs = replyDate.getTime();
    const html = renderToStaticMarkup(
      createElement(ChatTranscript, {
        session: chat,
        workingLabel: "Working",
        onCopy: () => {},
      })
    );
    expect((html.match(/class="agent-message-time"/g) || []).length).toBe(2);
    for (const date of [userDate, replyDate]) {
      expect(html).toContain(`dateTime="${date.toISOString()}"`);
      expect(html).toContain(
        date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })
      );
    }
    expect(html).toMatch(
      /aria-label="Copy your message"[^]*?<time class="agent-message-time"/
    );
    expect(html).toMatch(
      /aria-label="Copy response"[^]*?<time class="agent-message-time"/
    );
  });
  it("uses a recorded user turn time for older chats without inventing reply dates", () => {
    const chat = session("idle");
    const html = renderToStaticMarkup(
      createElement(ChatTranscript, {
        session: chat,
        workingLabel: "Working",
        onCopy: () => {},
      })
    );
    expect((html.match(/class="agent-message-time"/g) || []).length).toBe(1);
    expect(html).toContain('dateTime="1970-01-01T00:00:00.001Z"');
    delete chat.messages[0].turnStartedAtMs;
    chat.messages[3].createdAtMs = Number.MAX_VALUE;
    const undated = renderToStaticMarkup(
      createElement(ChatTranscript, {
        session: chat,
        workingLabel: "Working",
        onCopy: () => {},
      })
    );
    expect(undated).not.toContain("agent-message-time");
  });
});
