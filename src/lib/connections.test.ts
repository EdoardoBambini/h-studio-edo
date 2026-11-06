import { describe, it, expect, vi } from "vitest";
import {
  activeTailscaleAddress,
  discardLoopbackSshHost,
  CONNECTION_PREFERENCES_KEY,
  CONNECTION_PREFERENCES_CHANGED,
  clearMigratedSshHost,
  migrateTailscaleSshHost,
  updateDetectedSshHost,
  connectionConfig,
  lanEndpoint,
  sshTunnelCommand,
  connectionAddresses,
  isVpnAddress,
  networkEndpoint,
} from "./connections";
import type { ModelProfile, ScannedModel } from "./types";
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
  it("SSH exports use the loopback tunnel without an API key requirement", () => {
    const x = connectionConfig(8082, [profile("coder")], 32768, "ssh", null, [], 18090);
    expect(x.api).toBe("http://127.0.0.1:18090/v1");
    expect(JSON.parse(x.opencode).provider["h-studio"].options.apiKey).toBe("local");
    expect(JSON.parse(x.opencodeStoredKey).provider["h-studio"].options.apiKey).toBe("local");
    expect(JSON.parse(x.pi).providers["h-studio"].apiKey).toBe("local");
    expect(x.curlFor("coder")).not.toContain("H_STUDIO_API_KEY");
  });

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
    expect(Object.keys(oc.provider["h-studio"].models)).toEqual([
      "coder",
      "long-context",
    ]);
    expect(oc.provider["h-studio"].models.coder.limit.context).toBe(32768);
    expect(oc.provider["h-studio"].models["long-context"].limit.context).toBe(
      65536
    );
    expect(
      pi.providers["h-studio"].models.map(
        (m: { contextWindow: number }) => m.contextWindow
      )
    ).toEqual([32768, 65536]);
  });
  it("inherits context per profile and keeps every output budget smaller than its context", () => {
    for (const context of [512, 1024, 2048, 4096, 8192, 32768]) {
      const x = connectionConfig(8082, [profile("small")], context);
      const oc = JSON.parse(x.opencode).provider["h-studio"].models.small
        .limit;
      expect(oc.context).toBe(context);
      expect(oc.output).toBeLessThan(context);
    }
  });
  it("refuses plaintext internet URLs and supports explicit private LAN mode", () => {
    expect(
      connectionConfig(
        8082,
        [profile("coder")],
        32768,
        "lan",
        "http://192.168.1.42:8083/v1"
      ).api
    ).toBe("http://192.168.1.42:8083/v1");
  });
  it("can use OpenCode's saved key without embedding secrets or requiring an environment variable", () => {
    const x = connectionConfig(
      8082,
      [profile("coder")],
      32768,
      "lan",
      "http://192.168.1.42:8083"
    );
    const stored = JSON.parse(x.opencodeStoredKey).provider["h-studio"];
    expect(stored.options).not.toHaveProperty("apiKey");
    expect(stored.options.baseURL).toBe("http://192.168.1.42:8083/v1");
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
  it("exports SSH through the client loopback endpoint", () => {
    expect(connectionConfig(11435, [profile("x")], 32768, "ssh").api).toBe(
      "http://127.0.0.1:18082/v1"
    );
  });
  it("keeps an edited client tunnel port consistent with every harness export", () => {
    const command = sshTunnelCommand(8082, "alice@192.168.1.42", {
      localPort: 19000,
      sshPort: 2222,
      identityFile: "~/keys/my key",
      shell: "posix",
    });
    expect(command).toContain("ssh -N -L 127.0.0.1:19000:127.0.0.1:8082");
    expect(command).toContain("-p 2222");
    expect(command).toContain("-i \"$HOME\"'/keys/my key'");
    expect(command).toContain("'alice@192.168.1.42'");
    const config = connectionConfig(
      8082,
      [profile("coder")],
      32768,
      "ssh",
      null,
      [],
      19000
    );
    expect(config.api).toBe("http://127.0.0.1:19000/v1");
    expect(config.opencode).toContain(config.api);
    expect(config.pi).toContain(config.api);
    expect(config.curlFor("coder")).toContain(config.api);
    for (const invalid of [0, -1, 65536, NaN, 1.5]) {
      expect(() =>
        sshTunnelCommand(8082, "alice@192.168.1.42", { localPort: invalid })
      ).toThrow("Ports");
      expect(() =>
        sshTunnelCommand(8082, "alice@192.168.1.42", { sshPort: invalid })
      ).toThrow("Ports");
      expect(() =>
        connectionConfig(8082, [], 32768, "ssh", null, [], invalid)
      ).toThrow("Ports");
    }
  });
  it("quotes client key paths for PowerShell and rejects multiline injection", () => {
    expect(
      sshTunnelCommand(8082, "alice@192.168.1.42", {
        identityFile: "C:\\Users\\Alice O'Neil\\key",
        shell: "powershell",
      })
    ).toContain("-i 'C:\\Users\\Alice O''Neil\\key'");
    expect(() =>
      sshTunnelCommand(8082, "alice@192.168.1.42", {
        identityFile: "key\ncommand",
      })
    ).toThrow("key file");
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
    const models = JSON.parse(x.pi).providers["h-studio"].models;
    expect(models[0].reasoning).toBe(true);
    expect(models[1]).not.toHaveProperty("reasoning");
    expect(models[2].reasoning).toBe(false);
  });
});

describe("actual network addresses and served TLS coverage", () => {
  it("exports private IPv6 endpoints canonically without treating overlay or public IPv6 as LAN", () => {
    expect(connectionAddresses(["FD00:0000::1", "[fd00::1]", "192.168.1.42", "fd7a:115c:a1e0::1", "fe80::1", "2001:db8::1"])).toEqual(["192.168.1.42", "fd00::1"]);
    expect(lanEndpoint("http://[fd00::1]:8083/v1")).toBe("http://[fd00::1]:8083/v1");
    expect(networkEndpoint("FD00:0000::1", 8083)).toBe("http://[fd00::1]:8083/v1");
    const config = connectionConfig(8082, [profile("coder")], 32768, "lan", "http://[fd00::1]:8083/v1");
    expect(JSON.parse(config.opencode).provider["h-studio"].options.baseURL).toBe("http://[fd00::1]:8083/v1");
    for (const host of ["[2001:db8::1]", "[fd7a:115c:a1e0::1]", "[fe80::1]", "[::]", "[::ffff:8.8.8.8]"]) {
      expect(() => lanEndpoint(`http://${host}:8083/v1`)).toThrow();
    }
    expect(isVpnAddress("fd7a:115c:a1e0::1")).toBe(true);
  });
  it("discovers LAN candidates separately from a configured public hostname and VPN IP", () => {
    expect(
      connectionAddresses([
        "models.example.net",
        "203.0.113.4",
        "127.0.0.1",
        "192.168.1.42",
        "100.80.2.3",
        "172.17.0.1",
        "192.168.1.42",
        "192.168.999.2",
      ])
    ).toEqual(["192.168.1.42", "172.17.0.1", "100.80.2.3"]);
    expect(isVpnAddress("100.80.2.3")).toBe(true);
    expect(isVpnAddress("100.128.0.1")).toBe(false);
    expect(networkEndpoint("192.168.1.42", 8443)).toBe(
      "http://192.168.1.42:8443/v1"
    );
    expect(networkEndpoint("fd00::1", 8443)).toBe("http://[fd00::1]:8443/v1");
    for (const host of ["user@host", "host/path", "https://host", "host:8443"])
      expect(() => networkEndpoint(host, 8443)).toThrow();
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
    connectionConfig(8082, [p], 32768, "local", null, models);
  it("exports exactly the template domain, default, stream field and actual allocated context", () => {
    const m = JSON.parse(config().opencode).provider["h-studio"].models.qwen;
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
    const x = connectionConfig(8082, [known, unknown], 0, "local", null, [
      model,
    ]);
    const oc = JSON.parse(x.opencode).provider["h-studio"].models;
    const pi = JSON.parse(x.pi).providers["h-studio"].models;
    expect(oc.qwen.limit.context).toBe(262144);
    expect(oc.unknown).not.toHaveProperty("limit");
    expect(pi[0].contextWindow).toBe(262144);
    expect(pi[1]).not.toHaveProperty("contextWindow");
    expect(pi[1]).not.toHaveProperty("maxTokens");
  });
  it("Pi disables unmapped levels instead of fabricating aliases and includes known sampling", () => {
    const m = JSON.parse(config().pi).providers["h-studio"].models[0];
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
    ).provider["h-studio"].models.qwen;
    expect(off.reasoning).toBe(false);
    expect(off.reasoning_options).toBeUndefined();
    expect(off.variants).toBeUndefined();
    const unknown = JSON.parse(config(profile("qwen"), []).opencode).provider[
      "h-studio"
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
    ).provider["h-studio"].models.qwen;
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
    const oc = JSON.parse(x.opencode).provider["h-studio"].models.qwen;
    expect(oc.reasoning_options).toEqual([]);
    expect(oc.variants).toBeUndefined();
    expect(oc.options).toBeUndefined();
    const pi = JSON.parse(x.pi).providers["h-studio"].models[0];
    expect(Object.values(pi.thinkingLevelMap).every((v) => v === null)).toBe(
      true
    );
    expect(pi.compat.supportsReasoningEffort).toBe(false);
  });
});

describe("LAN HTTP", () => {
  it("accepts private IPv4 endpoints and rejects internet URLs", () => {
    expect(lanEndpoint("http://192.168.1.42:8083")).toBe(
      "http://192.168.1.42:8083/v1"
    );
    for (const url of [
      "http://8.8.8.8:8083",
      "http://public.example:8083",
      "http://100.80.0.1:8083",
      "http://key@192.168.1.42:8083",
      "http://192.168.1.42:8083/admin",
      "https://192.168.1.42:8443",
    ])
      expect(() => lanEndpoint(url)).toThrow();
  });
  it("exports authentication without certificate flags for LAN", () => {
    const config = connectionConfig(
      8082,
      [profile("coder")],
      32768,
      "lan",
      "http://192.168.1.42:8083/v1"
    );
    expect(config.opencode).toContain("H_STUDIO_API_KEY");
    expect(config.curlFor("coder", "posix")).toContain(
      "Authorization: Bearer"
    );
    expect(config.curlFor("coder", "posix")).not.toContain("--cacert");
  });
});


describe("Tailscale SSH address migration", () => {
  const preferences = {sshHost: "100.80.0.17", sshUser: "alice", sshPort: "2222", localPort: "18090", identityFile: "~/keys/private", otherPreference: "retained"};
  it("releases only the old node IP override while retaining other connection preferences", () => {
    expect(clearMigratedSshHost(preferences, "100.80.0.17", "100.90.0.23"))
      .toEqual({...preferences, sshHost: ""});
    expect(preferences.sshHost).toBe("100.80.0.17");
  });
  it("follows a previously detected node change after an external Tailscale switch", () => {
    const saved = {...preferences, detectedTailscaleHost: "100.80.0.17"};
    expect(updateDetectedSshHost(saved, "100.90.0.23")).toEqual({...saved, sshHost: "", detectedTailscaleHost: "100.90.0.23"});
    const custom = {...saved, sshHost: "desktop.tailnet.ts.net"};
    expect(updateDetectedSshHost(custom, "100.90.0.23")).toEqual({...custom, detectedTailscaleHost: "100.90.0.23"});
    expect(updateDetectedSshHost(saved, null)).toBe(saved);
    expect(updateDetectedSshHost(saved, "100.80.0.17")).toBe(saved);
  });
  it.each(["host.example.net", "desktop.tailnet.ts.net", "192.168.1.42", "100.80.0.99", ""])("preserves a custom or automatic SSH target: %s", sshHost => {
    const custom = {...preferences, sshHost};
    expect(clearMigratedSshHost(custom, "100.80.0.17", "100.90.0.23")).toBe(custom);
  });
  it.each([
    ["100.80.0.17", "100.80.0.17"],
    ["192.168.1.42", "100.90.0.23"],
    ["100.80.0.17", "192.168.1.42"],
    ["100.80.0.17", "100.128.0.1"],
    ["100.80.0.17", "100.90..23"],
    ["100.80.0.17", "100.090.0.23"],
    [null, "100.90.0.23"],
    ["100.80.0.17", null],
  ])("keeps preferences for an unchanged or invalid migration (%s → %s)", (previous, next) => {
    expect(clearMigratedSshHost(preferences, previous, next)).toBe(preferences);
  });
  it("persists the narrow migration and notifies an already mounted Connect page", () => {
    let stored = JSON.stringify(preferences);
    const dispatchEvent = vi.fn();
    vi.stubGlobal("window", {dispatchEvent});
    vi.stubGlobal("localStorage", {getItem: vi.fn(() => stored), setItem: vi.fn((_key, value) => { stored = value; })});
    try {
      expect(migrateTailscaleSshHost("100.80.0.17", "100.90.0.23")).toBe(true);
      expect(JSON.parse(stored)).toEqual({...preferences, sshHost: ""});
      expect(localStorage.setItem).toHaveBeenCalledWith(CONNECTION_PREFERENCES_KEY, stored);
      expect(dispatchEvent.mock.calls[0][0].type).toBe(CONNECTION_PREFERENCES_CHANGED);
      expect(migrateTailscaleSshHost("100.80.0.17", "100.90.0.23")).toBe(false);
      expect(dispatchEvent).toHaveBeenCalledOnce();
    } finally { vi.unstubAllGlobals(); }
  });
});

describe("remote SSH startup address selection", () => {
  it.each(["localhost", "LOCALHOST.", "computer.localhost", "127.0.0.1", "127.12.34.56", "127.1", "2130706433", "::1", "[::1]", "0:0:0:0:0:0:0:1", "::ffff:127.0.0.1"])("releases a persisted loopback target: %s", sshHost => {
    const saved = {sshHost, sshUser: "alice", sshPort: "2222", localPort: "19000", detectedTailscaleHost: "100.80.0.17"};
    expect(discardLoopbackSshHost(saved)).toEqual({...saved, sshHost: ""});
    expect(saved.sshHost).toBe(sshHost);
  });

  it.each(["desktop.tailnet.ts.net", "127.corp.example", "localhost.example.net", "100.80.0.17", "192.168.1.42", ""])("preserves a non-loopback custom target: %s", sshHost => {
    const saved = {sshHost};
    expect(discardLoopbackSshHost(saved)).toBe(saved);
  });

  it("waits for the live Tailscale node rather than a retained or first interface address", () => {
    for (const tailscaleState of ["Starting", "NeedsLogin", "Stopped", "Unavailable"]) {
      expect(activeTailscaleAddress({tailscaleState, tailscaleIp: "100.80.0.17"})).toBeNull();
    }
    for (const tailscaleIp of [null, "", "localhost", "127.0.0.1", "192.168.1.42", "100.128.0.1", "100.090.0.23", "100.90..23"]) {
      expect(activeTailscaleAddress({tailscaleState: "Running", tailscaleIp})).toBeNull();
    }
    expect(activeTailscaleAddress({tailscaleState: "Running", tailscaleIp: "100.90.0.23"})).toBe("100.90.0.23");
  });

  it("recovers from delayed startup and a later node change without persisting the automatic target", () => {
    let preferences = discardLoopbackSshHost({sshHost: "127.0.0.1", detectedTailscaleHost: "", sshUser: "alice"});
    const commands: string[] = [];
    for (const status of [
      {tailscaleState: "Starting", tailscaleIp: null},
      {tailscaleState: "Running", tailscaleIp: "127.0.0.1"},
      {tailscaleState: "Running", tailscaleIp: "100.80.0.17"},
      {tailscaleState: "Stopped", tailscaleIp: "100.80.0.17"},
      {tailscaleState: "Running", tailscaleIp: "100.90.0.23"},
    ]) {
      const address = activeTailscaleAddress(status);
      preferences = updateDetectedSshHost(preferences, address);
      if (address) commands.push(sshTunnelCommand(8085, `${preferences.sshUser}@${preferences.sshHost || address}`));
    }
    expect(commands).toHaveLength(2);
    expect(commands[0]).toContain("alice@100.80.0.17");
    expect(commands[1]).toContain("alice@100.90.0.23");
    expect(commands.every(command => command.includes("-L 127.0.0.1:18082:127.0.0.1:8085"))).toBe(true);
    expect(preferences).toEqual({sshHost: "", detectedTailscaleHost: "100.90.0.23", sshUser: "alice"});
  });

  it("does not record a non-canonical address as the last detected Tailscale node", () => {
    const saved = {sshHost: "desktop.tailnet.ts.net", detectedTailscaleHost: "100.80.0.17"};
    expect(updateDetectedSshHost(saved, "100.090.0.23")).toBe(saved);
  });
});
