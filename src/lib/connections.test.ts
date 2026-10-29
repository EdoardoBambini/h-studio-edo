import { describe, it, expect } from "vitest";
import {
  connectionConfig,
  connectionHealthPassed,
  secureRemoteEndpoint,
  sshTunnelCommand,
} from "./connections";
import type { ModelProfile, ScannedModel, RemoteHealthCheck } from "./types";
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
  it("refuses plaintext remote URLs and legacy LAN mode", () => {
    expect(() =>
      connectionConfig(
        8082,
        [profile("coder")],
        32768,
        "direct",
        "http://192.168.1.42:8083/v1"
      )
    ).toThrow("HTTPS");
    expect(() =>
      connectionConfig(8082, [profile("coder")], 32768, "lan" as never)
    ).toThrow("Unencrypted");
    for (const value of [
      "https://key@host.test/v1",
      "https://host.test/api/v1",
      "https://host.test/v1?key=secret",
      "https://host.test/v1#secret",
    ]) {
      expect(() => secureRemoteEndpoint(value)).toThrow();
    }
    expect(secureRemoteEndpoint("https://[fd00::1]:8443/v1/")).toBe(
      "https://[fd00::1]:8443/v1"
    );
  });
  it("can use OpenCode's saved key without embedding secrets or requiring an environment variable", () => {
    const x = connectionConfig(
      8082,
      [profile("coder")],
      32768,
      "direct",
      "https://models.test:8443"
    );
    const stored = JSON.parse(x.opencodeStoredKey).provider["llama-deck"];
    expect(stored.options).not.toHaveProperty("apiKey");
    expect(stored.options.baseURL).toBe("https://models.test:8443/v1");
    expect(Object.keys(stored.models)).toEqual(["coder"]);
  });
  it("binds SSH forwarding to loopback, fails on a busy port, and quotes destinations", () => {
    expect(sshTunnelCommand(8082, "user@server.local")).toContain(
      "-L 127.0.0.1:18082:127.0.0.1:8082"
    );
    expect(sshTunnelCommand(8082, "user@server.local")).toContain(
      "ExitOnForwardFailure=yes"
    );
    expect(sshTunnelCommand(8082, "user@server's-host")).toContain(
      "server'\\''s-host"
    );
    expect(() => sshTunnelCommand(8082, "-oProxyCommand=evil")).toThrow();
    expect(() => sshTunnelCommand(8082, "user@host\nextra")).toThrow();
  });
  it("generates a PowerShell request with real environment syntax and managed CA, avoiding native JSON quoting", () => {
    const x = connectionConfig(
      8082,
      [profile("coder")],
      32768,
      "direct",
      "https://models.test:8443"
    );
    const command = x.curlFor("coder", "powershell", true);
    expect(command).toContain(" | curl.exe '");
    expect(command).toContain("$env:LLAMA_DECK_API_KEY");
    expect(command).toContain("--cacert 'llama-deck-ca.crt'");
    expect(command).toContain("--data-binary '@-'");
    expect(command).not.toContain("--data-raw");
    expect(x.curlFor("coder", "posix", true)).toContain("$LLAMA_DECK_API_KEY");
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

describe("GGUF-backed harness capabilities", () => {
  const model: ScannedModel = {
    id: "qwen",
    name: "Qwen",
    path: "/models/qwen.gguf",
    sizeBytes: 1,
    quantization: null,
    architecture: "qwen35",
    contextLength: 262144,
    isAuxiliary: false,
    exposed: true,
    modifiedAt: null,
    capabilities: {
      source: "gguf-chat-template",
      reasoning: true,
      thinkingToggle: true,
      reasoningEffort: true,
      reasoningEffortLevels: ["low", "medium", "xhigh"],
      reasoningEffortDefault: "xhigh",
      toolCalls: true,
    },
    modelDefaults: {
      temperature: 1,
      topP: 0.95,
      topK: 20,
      minP: null,
      repeatPenalty: null,
      source: "gguf",
    },
  };
  const config = (p = profile("qwen"), models = [model]) =>
    connectionConfig(8082, [p], 32768, "local", null, null, models);
  it("exports exactly the template domain, default, stream field and actual allocated context", () => {
    const m = JSON.parse(config().opencode).provider["llama-deck"].models.qwen;
    expect(m.reasoning_options).toEqual([
      { type: "effort", values: ["low", "medium", "xhigh"] },
    ]);
    expect(m.options.reasoningEffort).toBe("xhigh");
    expect(m.reasoning).toBe(true);
    expect(m.tool_call).toBe(true);
    expect(m.interleaved).toEqual({ field: "reasoning_content" });
    expect(m.limit.context).toBe(32768);
    expect(m.variants.none.reasoningEffort).toBe("none");
  });
  it("resolves model maximum independently for each profile and omits unknown limits", () => {
    const known = profile("qwen");
    const unknown = profile("unknown");
    const x = connectionConfig(8082, [known, unknown], 0, "local", null, null, [
      model,
    ]);
    const oc = JSON.parse(x.opencode).provider["llama-deck"].models;
    const pi = JSON.parse(x.pi).providers["llama-deck"].models;
    expect(oc.qwen.limit.context).toBe(262144);
    expect(oc.unknown).not.toHaveProperty("limit");
    expect(pi[0].contextWindow).toBe(262144);
    expect(pi[1]).not.toHaveProperty("contextWindow");
    expect(pi[1]).not.toHaveProperty("maxTokens");
  });
  it("Pi disables unmapped levels instead of fabricating aliases and includes known sampling", () => {
    const m = JSON.parse(config().pi).providers["llama-deck"].models[0];
    expect(m.thinkingLevelMap).toEqual({
      off: "none",
      minimal: null,
      low: "low",
      medium: "medium",
      high: null,
      xhigh: "xhigh",
      max: null,
    });
    expect(m.compat).toMatchObject({
      supportsReasoningEffort: true,
      supportsDeveloperRole: false,
    });
    expect(m.samplingParams).toEqual({
      temperature: 1,
      top_p: 0.95,
      top_k: 20,
    });
  });
  it("honors profile overrides and omits unknown capabilities", () => {
    const off = JSON.parse(
      config({ ...profile("qwen"), reasoning: "off" }).opencode
    ).provider["llama-deck"].models.qwen;
    expect(off.reasoning).toBe(false);
    expect(off.reasoning_options).toBeUndefined();
    expect(off.variants).toBeUndefined();
    const unknown = JSON.parse(config(profile("qwen"), []).opencode).provider[
      "llama-deck"
    ].models.qwen;
    for (const key of [
      "reasoning",
      "reasoning_options",
      "options",
      "tool_call",
      "interleaved",
    ])
      expect(unknown).not.toHaveProperty(key);
    const invalid = JSON.parse(
      config({ ...profile("qwen"), reasoningEffort: "high" }).opencode
    ).provider["llama-deck"].models.qwen;
    expect(invalid.options).toBeUndefined();
  });
  it("does not manufacture effort levels for a toggle-only or unenumerated template", () => {
    const toggle = {
      ...model,
      capabilities: {
        source: "gguf-chat-template" as const,
        reasoning: true,
        thinkingToggle: true,
        reasoningEffort: null,
      },
    };
    const x = config(profile("qwen"), [toggle]);
    const oc = JSON.parse(x.opencode).provider["llama-deck"].models.qwen;
    expect(oc.reasoning_options).toEqual([]);
    expect(oc.variants).toBeUndefined();
    expect(oc.options).toBeUndefined();
    const pi = JSON.parse(x.pi).providers["llama-deck"].models[0];
    expect(Object.values(pi.thinkingLevelMap).every((v) => v === null)).toBe(
      true
    );
    expect(pi.compat.supportsReasoningEffort).toBe(false);
  });
});

describe("server connection check feedback", () => {
  const healthy: RemoteHealthCheck = {
    checkedAt: "2026-10-29T10:00:00Z",
    transport: "https",
    listenerReady: true,
    tlsTrusted: true,
    authenticationValid: true,
    upstreamReady: true,
    advertisedHostMatches: true,
    externalReachability: "not-tested",
    error: null,
  };
  it("requires every actual server check and never treats unknown TLS identity as success", () => {
    expect(connectionHealthPassed(healthy)).toBe(true);
    for (const key of [
      "listenerReady",
      "tlsTrusted",
      "authenticationValid",
      "upstreamReady",
      "advertisedHostMatches",
    ] as const) {
      expect(connectionHealthPassed({ ...healthy, [key]: false })).toBe(false);
    }
    expect(connectionHealthPassed({ ...healthy, tlsTrusted: null })).toBe(
      false
    );
    expect(
      connectionHealthPassed({ ...healthy, advertisedHostMatches: null })
    ).toBe(false);
    expect(connectionHealthPassed({ ...healthy, error: "Probe failed" })).toBe(
      false
    );
    expect(connectionHealthPassed({ ...healthy, transport: "lan" })).toBe(
      false
    );
    expect(connectionHealthPassed(undefined)).toBe(false);
  });
});
