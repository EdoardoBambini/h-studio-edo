import {describe, expect, it} from "vitest";
import type {AgentMessage} from "./agent";
import {estimateTurnHeight, turnLayoutVersion} from "./virtualTranscript";
import type {ChatTurn} from "./chatTurns";

const message = (id: string, role: string, content: string): AgentMessage => ({id, role, content});
const turn = (): ChatTurn => ({id: "u", user: message("u", "user", "Review this project"), messages: [
  {...message("r", "assistant", ""), reasoning: "Reasoning ".repeat(1000)},
  message("final", "assistant", "The files have been reviewed."),
]});
describe("virtual transcript layout metadata", () => {
  it("reserves wrapped final text across the full range instead of a fixed placeholder", () => {
    const short = turn(), long = turn();
    long.messages[1].content = "A line of final output that wraps and occupies visible space.\n".repeat(80);
    expect(estimateTurnHeight(long, "idle", 780)).toBeGreaterThan(estimateTurnHeight(short, "idle", 780) * 4);
    expect(estimateTurnHeight(long, "idle", 260)).toBeGreaterThan(estimateTurnHeight(long, "idle", 780));
  });
  it("does not count hidden historical tool payloads as visible layout", () => {
    const before = turn(), after = turn();
    after.messages.splice(1, 0, message("result", "tool", "Large hidden tool output\n".repeat(20000)));
    expect(estimateTurnHeight(after, "idle", 780)).toBe(estimateTurnHeight(before, "idle", 780));
    expect(turnLayoutVersion(after, "idle")).not.toBe(turnLayoutVersion(before, "idle"));
  });
  it("invalidates measurements for same-length edits and in-place message updates", () => {
    const value = turn();
    const before = turnLayoutVersion(value, "idle");
    value.messages[1].content = "First line\nSecond";
    const edited = turnLayoutVersion(value, "idle");
    expect(edited).not.toBe(before);
    value.messages[1].content = "First line Second";
    expect(value.messages[1].content.length).toBe(17);
    expect(turnLayoutVersion(value, "idle")).not.toBe(edited);
    expect(turnLayoutVersion(value, "running")).not.toBe(turnLayoutVersion(value, "idle"));
  });
});
