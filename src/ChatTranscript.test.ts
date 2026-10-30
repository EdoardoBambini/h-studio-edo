import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ChatTranscript } from "./ChatTranscript";
import type { ActiveWork, AgentSession } from "./lib/agent";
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

function renderWork(status: string, work: ActiveWork, complete = false) {
  const session = {
    id: "chat", status,
    messages: [
      {id: "user", role: "user", content: "Work"},
      {id: "assistant", role: "assistant", content: "", reasoning: "Inspect the file", toolCalls: [
        {id: "first", name: "write_file", arguments: '{"path":"first.txt"}'},
        {id: "second", name: "shell", arguments: '{"command":"test"}'},
      ]},
      ...(complete ? [{id: "result", role: "tool", toolCallId: "first", content: "Done"}] : []),
    ],
  } as AgentSession;
  return renderToStaticMarkup(createElement(ChatTranscript, {session, workingLabel: "Working", activeWork: work, onCopy: () => {}}));
}
const shines = (html: string) => html.match(/class="disclosure-shine"/g)?.length || 0;

describe("active work shine", () => {
  it("highlights the running tool alone rather than every pending call", () => {
    const html = renderWork("running", {kind: "tool", callId: "first"});
    expect(shines(html)).toBe(2); // turn heading and the executing tool
    const first = html.indexOf("Writing");
    expect(html.slice(0, first).lastIndexOf('class="disclosure-shine"')).toBeGreaterThan(html.indexOf("Inspect the file"));
    expect(shines(renderWork("running", {kind: "tool", callId: "first"}, true))).toBe(1);
  });
  it("moves from reasoning to response and pauses during approvals or completion", () => {
    expect(shines(renderWork("running", {kind: "reasoning"}))).toBe(2);
    expect(shines(renderWork("running", {kind: "response"}))).toBe(1);
    expect(shines(renderWork("approval", {kind: "tool", callId: "first"}))).toBe(0);
    expect(shines(renderWork("idle", {kind: "reasoning"}))).toBe(0);
  });
});


describe("chat failures in the transcript", () => {
  const render = (chat: AgentSession, failure?: string) => renderToStaticMarkup(
    createElement(ChatTranscript, {session: chat, failure, workingLabel: "Working", onCopy: () => {}}));
  it("keeps the latest failure visible outside collapsible work, including old sessions", () => {
    const chat = session("error"); chat.lastError = "Provider disconnected";
    const html = render(chat);
    expect(html).toContain('class="agent-turn-error" role="alert"');
    expect(html).toContain("Provider disconnected");
    expect(html.indexOf("Provider disconnected")).toBeGreaterThan(html.indexOf("Final answer"));
  });
  it("retains a previous turn's error after a successful follow-up", () => {
    const chat = session("idle");
    chat.messages[0].turnStatus = "error";
    chat.messages[0].turnError = "Earlier provider failure";
    chat.messages.push({id:"next", role:"user", content:"Try again"}, {id:"done", role:"assistant", content:"Success"});
    const html = render(chat);
    expect(html).toContain("Earlier provider failure");
    expect(html.indexOf("Earlier provider failure")).toBeLessThan(html.indexOf("Try again"));
    expect(html).toContain("Success");
  });
  it("shows send failures with no messages and does not treat cancellation as an error", () => {
    const empty = session("idle"); empty.messages = [];
    expect(render(empty, "Unable to send")).toContain("Unable to send");
    empty.sendError = "Saved send failure";
    expect(render(empty)).toContain("Saved send failure");
    const cancelled = session("cancelled"); cancelled.lastError = "Cancelled";
    expect(render(cancelled)).not.toContain('class="agent-turn-error"');
  });
});
