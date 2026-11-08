import { describe, expect, it } from "vitest";
import {
  AUTO_CONTEXT,
  declaredModelContext,
  resolveContextSize,
  resolveModelContext,
} from "./modelContext";

describe("model-derived context policy", () => {
  it("keeps Auto distinct from fixed model maximum and never reports its sentinel as a token budget", () => {
    expect(resolveContextSize(AUTO_CONTEXT, 262144)).toBeNull();
    expect(resolveModelContext({contextSize:null}, AUTO_CONTEXT, {contextLength:262144})).toBeNull();
    expect(resolveModelContext({contextSize:AUTO_CONTEXT}, 32768, {contextLength:262144})).toBeNull();
    expect(resolveModelContext({contextSize:0}, AUTO_CONTEXT, {contextLength:262144})).toBe(262144);
    expect(resolveModelContext({contextSize:8192}, AUTO_CONTEXT, {contextLength:262144})).toBe(8192);
  });

  it("resolves independently for every model without imposing a global cap", () => {
    expect(
      resolveModelContext({ contextSize: null }, 0, { contextLength: 4096 })
    ).toBe(4096);
    expect(
      resolveModelContext({ contextSize: null }, 0, { contextLength: 262144 })
    ).toBe(262144);
  });
  it("preserves explicit profile and global allocations", () => {
    expect(
      resolveModelContext({ contextSize: null }, 32768, {
        contextLength: 131072,
      })
    ).toBe(32768);
    expect(
      resolveModelContext({ contextSize: 8192 }, 0, { contextLength: 131072 })
    ).toBe(8192);
    expect(
      resolveModelContext({ contextSize: 0 }, 32768, { contextLength: 131072 })
    ).toBe(131072);
    expect(
      resolveModelContext({ contextSize: 32768 }, 0, { contextLength: 4096 })
    ).toBe(32768);
  });
  it("caps inherited app defaults at a smaller model limit while preserving deliberate profile overrides", () => {
    expect(
      resolveModelContext({ contextSize: null }, 32768, { contextLength: 8192 })
    ).toBe(8192);
    expect(
      resolveModelContext({ contextSize: null }, 32768, { contextLength: null })
    ).toBe(32768);
    expect(
      resolveModelContext({ contextSize: 32768 }, 32768, {
        contextLength: 8192,
      })
    ).toBe(32768);
    expect(
      resolveModelContext({ contextSize: 0 }, 32768, { contextLength: 8192 })
    ).toBe(8192);
  });
  it("does not advertise zero or fabricate an absent or malformed model limit", () => {
    expect(resolveModelContext({ contextSize: null }, 0)).toBeNull();
    for (const invalid of [
      null,
      undefined,
      0,
      -1,
      4096.5,
      NaN,
      Infinity,
      2147483648,
    ]) {
      expect(declaredModelContext(invalid)).toBeNull();
      expect(resolveContextSize(0, invalid)).toBeNull();
    }
    expect(resolveContextSize(0, 256)).toBe(256);
  });
});
