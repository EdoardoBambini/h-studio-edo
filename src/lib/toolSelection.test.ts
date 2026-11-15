import { describe, expect, it } from "vitest";
import { toggleToolSelection, toolSelectionState } from "./toolSelection";

const keys = ["read", "write", "terminal", "internet", "skills", "plugins"] as const;
const enabled = Object.fromEntries(keys.map(key => [key, true])) as Record<typeof keys[number], boolean>;
const disabled = Object.fromEntries(keys.map(key => [key, false])) as Record<typeof keys[number], boolean>;

describe("aggregate tool selection", () => {
  it("turns all enabled tools off in one patch", () => {
    expect(toolSelectionState(enabled, keys)).toBe("all");
    expect(toggleToolSelection(enabled, keys)).toEqual(disabled);
  });
  it("turns an empty or partial selection fully on", () => {
    const partial = {...disabled, read: true, plugins: true};
    expect(toolSelectionState(disabled, keys)).toBe("none");
    expect(toolSelectionState(partial, keys)).toBe("mixed");
    expect(toggleToolSelection(disabled, keys)).toEqual(enabled);
    expect(toggleToolSelection(partial, keys)).toEqual(enabled);
  });
  it("leaves permissions and unrelated configuration out of the atomic patch", () => {
    const config = Object.freeze({...disabled, read: true, permissionMode: "ask", systemPrompt: "Keep these instructions"});
    const patch = toggleToolSelection(config, keys);
    expect(Object.keys(patch).sort()).toEqual([...keys].sort());
    expect(config.read).toBe(true);
    expect(config.internet).toBe(false);
    expect({...config, ...patch}).toEqual({...config, ...enabled});
  });
  it("uses the caller's feature set rather than a duplicate hardcoded list", () => {
    const config = {custom: true, ignored: false};
    expect(toolSelectionState(config, ["custom"])).toBe("all");
    expect(toggleToolSelection(config, ["custom"])).toEqual({custom: false});
    expect(toolSelectionState({}, [])).toBe("none");
    expect(toggleToolSelection({}, [])).toEqual({});
  });
});
