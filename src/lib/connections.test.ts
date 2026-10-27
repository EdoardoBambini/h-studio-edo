import { describe, it, expect } from "vitest";
import { connectionConfig } from "./connections";
import type { ModelProfile } from "./types";
const profile = (
  apiAlias: string,
  contextSize: number | null = null
): ModelProfile => ({
  id: apiAlias,
  apiAlias,
  name: apiAlias,
  modelPath: "/models/" + apiAlias + ".gguf",
  enabled: true,
  contextSize,
  reasoning: "auto",
  reasoningBudget: null,
  reasoningEffort: null,
  temperature: null,
  topP: null,
  topK: null,
  minP: null,
  repeatPenalty: null,
  gpuLayers: null,
  device: null,
  draft: null,
  flashAttention: null,
  fit: null,
});
describe("multi-model harness exports", () => {
  it("exports all enabled aliases with separate allocated contexts and no forced default model", () => {
    const profiles = [
      profile("coder", 32768),
      profile("long-context", 65536),
      { ...profile("hidden"), enabled: false },
    ];
    const x = connectionConfig(8082, profiles, 8192);
    const oc = JSON.parse(x.opencode);
    const pi = JSON.parse(x.pi);
    expect(oc.model).toBeUndefined();
    expect(Object.keys(oc.provider["llama-deck"].models)).toEqual([
      "coder",
      "long-context",
    ]);
    expect(oc.provider["llama-deck"].models.coder.limit.context).toBe(32768);
    expect(oc.provider["llama-deck"].models["long-context"].limit.context).toBe(
      65536
    );
    expect(
      pi.providers["llama-deck"].models.map(
        (m: { contextWindow: number }) => m.contextWindow
      )
    ).toEqual([32768, 65536]);
  });
  it("inherits context per profile and keeps every output budget smaller than its context", () => {
    for (const context of [512, 1024, 2048, 4096, 8192, 32768]) {
      const x = connectionConfig(8082, [profile("small")], context);
      const oc = JSON.parse(x.opencode).provider["llama-deck"].models.small
        .limit;
      expect(oc.context).toBe(context);
      expect(oc.output).toBeLessThan(context);
    }
  });
  it("exports direct HTTPS authentication as environment references without secrets", () => {
    const x = connectionConfig(
      8082,
      [profile("coder")],
      32768,
      "direct",
      "https://models.example:8443/v1"
    );
    expect(x.api).toBe("https://models.example:8443/v1");
    expect(JSON.parse(x.opencode).provider["llama-deck"].options.apiKey).toBe(
      "{env:LLAMA_DECK_API_KEY}"
    );
    expect(JSON.parse(x.pi).providers["llama-deck"].apiKey).toBe(
      "$LLAMA_DECK_API_KEY"
    );
    expect(x.curlFor("coder")).toContain(
      "Authorization: Bearer $LLAMA_DECK_API_KEY"
    );
  });
  it("uses authenticated LAN inference without changing local or SSH URLs", () => {
    const x = connectionConfig(
      8082,
      [profile("coder")],
      32768,
      "lan",
      null,
      "http://192.168.1.42:8083/v1/"
    );
    expect(x.api).toBe("http://192.168.1.42:8083/v1");
    expect(JSON.parse(x.opencode).provider["llama-deck"].options.apiKey).toBe(
      "{env:LLAMA_DECK_API_KEY}"
    );
    expect(JSON.parse(x.pi).providers["llama-deck"]).toMatchObject({
      apiKey: "$LLAMA_DECK_API_KEY",
      authHeader: true,
    });
    expect(x.curlFor("coder")).toContain(
      "Authorization: Bearer $LLAMA_DECK_API_KEY"
    );
    expect(connectionConfig(8082, [profile("coder")], 32768).api).toBe(
      "http://127.0.0.1:8082/v1"
    );
  });
  it("keeps the loopback SSH endpoint distinct from the direct endpoint", () => {
    expect(connectionConfig(11435, [profile("x")], 32768, "ssh").api).toBe(
      "http://127.0.0.1:18082/v1"
    );
  });
  it("escapes shell JSON while preserving exact aliases and rejects duplicate aliases", () => {
    const x = connectionConfig(8082, [profile("publisher's-model")], 32768);
    expect(x.curlFor("publisher's-model")).toContain("publisher'\\''s-model");
    expect(() =>
      connectionConfig(8082, [profile("same"), profile("same")], 32768)
    ).toThrow("unique");
  });
  it("reasoning flags stay per profile, with auto omitted instead of guessed", () => {
    const x = connectionConfig(
      8082,
      [
        { ...profile("on"), reasoning: "on" },
        profile("auto"),
        { ...profile("off"), reasoning: "off" },
      ],
      32768
    );
    const models = JSON.parse(x.pi).providers["llama-deck"].models;
    expect(models[0].reasoning).toBe(true);
    expect(models[1]).not.toHaveProperty("reasoning");
    expect(models[2].reasoning).toBe(false);
  });
});
