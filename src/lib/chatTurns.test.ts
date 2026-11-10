import { describe, expect, it } from "vitest";
import type { AgentMessage } from "./agent";
import {
  finalTurnMessage,
  formatWorkDuration,
  groupChatTurns,
} from "./chatTurns";
const message = (id: string, role: string, content = id): AgentMessage => ({
  id,
  role,
  content,
});
describe("conversation work turns", () => {
  it("keeps commentary, calls and results in their user's turn", () => {
    const input = [
      message("u1", "user"),
      message("a1", "assistant"),
      message("t1", "tool"),
      message("a2", "assistant"),
      message("u2", "user"),
      message("a3", "assistant"),
    ];
    const turns = groupChatTurns(input);
    expect(turns.map((turn) => turn.id)).toEqual(["u1", "u2"]);
    expect(turns[0].messages.map((item) => item.id)).toEqual([
      "a1",
      "t1",
      "a2",
    ]);
    expect(finalTurnMessage(turns[0], "idle")?.id).toBe("a2");
    for (const status of [
      "running",
      "approval",
      "error",
      "cancelled",
      "interrupted",
    ])
      expect(finalTurnMessage(turns[0], status)).toBeUndefined();
  });
  it("does not promote a tool call or a tool result to a final answer", () => {
    const toolCall = {
      ...message("call", "assistant", "Checking"),
      toolCalls: [{ id: "c", name: "read_file", arguments: "{}" }],
    };
    expect(
      finalTurnMessage(groupChatTurns([toolCall])[0], "idle")
    ).toBeUndefined();
    expect(
      finalTurnMessage(groupChatTurns([message("r", "tool")])[0], "idle")
    ).toBeUndefined();
    expect(
      finalTurnMessage(
        groupChatTurns([message("empty", "assistant", "")])[0],
        "idle"
      )
    ).toBeUndefined();
  });
  it("shows an image attachment as the final response without filler text", () => {
    const image = {
      ...message("image", "assistant", ""),
      attachments: [{id: "png", fileName: "generated.png", mimeType: "image/png", sizeBytes: 1024}],
    };
    const [turn] = groupChatTurns([message("prompt", "user"), image]);
    expect(finalTurnMessage(turn, "idle")).toBe(image);
    expect(finalTurnMessage(turn, "cancelled")).toBeUndefined();
  });
  it("supports old transcripts and formats real elapsed time", () => {
    expect(groupChatTurns([message("a", "assistant")])[0].user).toBeUndefined();
    expect(formatWorkDuration(0)).toBe("0s");
    expect(formatWorkDuration(1632345)).toBe("27m 12s");
    expect(formatWorkDuration(3661234)).toBe("1h 1m");
    expect(formatWorkDuration(-1)).toBe("0s");
  });
});
