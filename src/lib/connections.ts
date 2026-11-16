import { configurationModel } from "./modelConfigurations";
import type { ConnectionSetupStatus, ModelProfile, ScannedModel } from "./types";
import { resolveModelContext } from "./modelContext";
export type ConnectionMode = "local" | "ssh" | "lan";
export const CONNECTION_PREFERENCES_KEY = "h-studio.connections.v1";
export const CONNECTION_PREFERENCES_CHANGED = "h-studio-connections-changed";

/** Remote SSH targets identify this provider computer, never the client's loopback endpoint. */
export function discardLoopbackSshHost<T extends {sshHost: string}>(preferences: T): T {
  const host = preferences.sshHost.trim();
  let normalized = host.toLowerCase().replace(/\.$/, "");
  if (!/[\s/@?#\\]/.test(host)) {
    try { normalized = new URL(`http://${host.includes(":") && !host.startsWith("[") ? `[${host}]` : host}`).hostname.toLowerCase().replace(/\.$/, ""); }
    catch { /* Malformed custom input remains visible for normal validation. */ }
  }
  return normalized === "localhost" || normalized.endsWith(".localhost") ||
    normalized === "[::1]" || /^127(?:\.\d{1,3}){3}$/.test(normalized) ||
    /^\[::ffff:7f[0-9a-f]{2}:[0-9a-f]{1,4}\]$/.test(normalized)
    ? {...preferences, sshHost: ""} : preferences;
}

/** A startup probe without a current daemon address cannot enable remote instructions. */
export function activeTailscaleAddress(setup: Pick<ConnectionSetupStatus, "tailscaleState" | "tailscaleIp"> | null | undefined): string | null {
  const address = setup?.tailscaleIp?.trim() || "";
  return setup?.tailscaleState === "Running" && isCanonicalTailIp(address) ? address : null;
}

function isCanonicalTailIp(value: string) {
  return isVpnAddress(value) && value.split(".").every(part => String(Number(part)) === part);
}

/** Keep custom SSH targets; release only an explicit override of the old node IP. */
export function clearMigratedSshHost<T extends {sshHost: string}>(
  preferences: T,
  previousAddress: string | null | undefined,
  nextAddress: string | null | undefined,
): T {
  const previous = previousAddress?.trim() || "";
  const next = nextAddress?.trim() || "";
  if (!isCanonicalTailIp(previous) || !isCanonicalTailIp(next) || previous === next || preferences.sshHost.trim() !== previous)
    return preferences;
  return {...preferences, sshHost: ""};
}

/** Follow a node change across app restarts without replacing deliberate aliases. */
export function updateDetectedSshHost<T extends {sshHost: string; detectedTailscaleHost: string}>(
  preferences: T,
  nextAddress: string | null | undefined,
): T {
  if (!nextAddress || !isCanonicalTailIp(nextAddress)) return preferences;
  const updated = clearMigratedSshHost(preferences, preferences.detectedTailscaleHost, nextAddress);
  return updated.detectedTailscaleHost === nextAddress
    ? updated
    : {...updated, detectedTailscaleHost: nextAddress};
}

/** Synchronize Connect even when the system setup started from another page. */
export function migrateTailscaleSshHost(
  previousAddress: string | null | undefined,
  nextAddress: string | null | undefined,
): boolean {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(CONNECTION_PREFERENCES_KEY) || "null");
    if (!saved || typeof saved !== "object" || Array.isArray(saved) || !("sshHost" in saved) || typeof saved.sshHost !== "string") return false;
    const updated = clearMigratedSshHost(discardLoopbackSshHost(saved as {sshHost: string}), previousAddress, nextAddress);
    if (updated === saved) return false;
    localStorage.setItem(CONNECTION_PREFERENCES_KEY, JSON.stringify(updated));
    if (typeof window !== "undefined") window.dispatchEvent(new Event(CONNECTION_PREFERENCES_CHANGED));
    return true;
  } catch { return false; }
}

/** Interface addresses are candidates, not a promise of reachability from a client. */
/** Return the URL-canonical IPv6 literal without brackets, never a hostname. */
function canonicalIpv6(address: string): string | null {
  const value = address.startsWith("[") && address.endsWith("]") ? address.slice(1, -1) : address;
  if (!value.includes(":") || !/^[0-9a-f:.]+$/i.test(value)) return null;
  try { return new URL(`http://[${value}]/`).hostname.slice(1, -1); }
  catch { return null; }
}
export function isVpnAddress(address: string): boolean {
  const ipv6 = canonicalIpv6(address);
  if (ipv6) return ipv6.startsWith("fd7a:115c:a1e0:");
  const parts = address.split(".").map(Number);
  return (
    parts.length === 4 &&
    parts.every((part) => Number.isInteger(part) && part >= 0 && part <= 255) &&
    parts[0] === 100 &&
    parts[1] >= 64 &&
    parts[1] <= 127
  );
}
export function connectionAddresses(addresses: string[]): string[] {
  return [
    ...new Set(
      addresses.map(address => canonicalIpv6(address) || address).filter((address) => {
        const ipv6 = canonicalIpv6(address);
        if (ipv6) return /^f[cd][0-9a-f]{2}:/.test(ipv6) && !isVpnAddress(ipv6);
        const parts = address.split(".");
        return (
          parts.length === 4 &&
          parts.every(
            (part) => /^\d{1,3}$/.test(part) && Number(part) <= 255
          ) &&
          (address.startsWith("10.") ||
            address.startsWith("192.168.") ||
            (parts[0] === "172" &&
              Number(parts[1]) >= 16 &&
              Number(parts[1]) <= 31) ||
            address.startsWith("169.254.") ||
            isVpnAddress(address))
        );
      })
    ),
  ].sort((a, b) => {
    const priority = (value: string) =>
      value.startsWith("192.168.")
        ? 0
        : value.startsWith("10.")
        ? 1
        : value.includes(":")
        ? 3
        : isVpnAddress(value)
        ? 4
        : value.startsWith("169.254.")
        ? 5
        : 2;
    return (
      priority(a) - priority(b) ||
      a.localeCompare(b, undefined, { numeric: true })
    );
  });
}
export function networkEndpoint(host: string, port: number): string {
  const parsed = new URL(
    `http://${
      host.includes(":") && !host.startsWith("[") ? `[${host}]` : host
    }:${validPort(port)}/v1`
  );
  if (canonicalIpv6(host)) return parsed.origin + "/v1";
  if (parsed.hostname !== host && parsed.hostname !== `[${host}]`) {
    // URL parsing normalizes DNS case; never accept paths, credentials or ports in a host field.
    if (parsed.hostname.toLowerCase() !== host.toLowerCase())
      throw new Error("Enter a hostname or IP without a scheme, port or path.");
  }
  return parsed.origin + "/v1";
}
export function lanEndpoint(value: string): string {
  const parsed = new URL(value);
  if (
    parsed.protocol !== "http:" ||
    parsed.username ||
    parsed.password ||
    parsed.search ||
    parsed.hash ||
    !["", "/", "/v1", "/v1/"].includes(parsed.pathname) ||
    !connectionAddresses([parsed.hostname]).length ||
    isVpnAddress(parsed.hostname)
  ) {
    throw new Error(
      "LAN HTTP requires a private IPv4 or unique-local IPv6 address without credentials or extra paths."
    );
  }
  return parsed.origin + "/v1";
}
export function outputBudget(context: number) {
  return Math.min(8192, Math.max(256, context - 1024));
}
export function profileContext(
  profile: ModelProfile,
  defaultContext: number,
  library: ScannedModel[] = []
): number | null {
  return resolveModelContext(
    profile,
    defaultContext,
    configurationModel(profile, library)
  );
}
function validPort(port: number): number {
  if (!Number.isInteger(port) || port < 1 || port > 65535)
    throw new Error("Ports must be whole numbers between 1 and 65535.");
  return port;
}
export function sshTunnelCommand(
  port: number,
  destination: string,
  options: {
    localPort?: number;
    sshPort?: number;
    identityFile?: string;
    shell?: "posix" | "powershell";
  } = {}
) {
  // Quote an argument, never interpolate shell syntax or permit SSH options as a destination.
  if (
    !destination ||
    destination.startsWith("-") ||
    /[\r\n\0]/.test(destination)
  )
    throw new Error("Enter an SSH destination such as user@server.local.");
  const quote = options.shell === "powershell" ? quotePowerShell : quoteShell;
  const identity = options.identityFile?.trim();
  if (identity && /[\r\n\0]/.test(identity))
    throw new Error("Enter a valid key file path on the client.");
  const identityArgument = identity?.startsWith("~/")
    ? options.shell === "powershell"
      ? `("$HOME" + ${quote(identity.slice(1))})`
      : `"$HOME"${quote(identity.slice(1))}`
    : identity
    ? quote(identity)
    : "";
  const sshPort = validPort(options.sshPort ?? 22);
  return `ssh -N -L 127.0.0.1:${validPort(
    options.localPort ?? 18082
  )}:127.0.0.1:${validPort(port)}${sshPort !== 22 ? ` -p ${sshPort}` : ""}${
    identityArgument ? ` -i ${identityArgument}` : ""
  } -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -- ${quote(
    destination
  )}`;
}
function quotePowerShell(value: string) {
  return "'" + value.replaceAll("'", "''") + "'";
}
function quoteShell(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}
const PI_LEVELS = ["minimal", "low", "medium", "high", "xhigh", "max"];
export function harnessMetadata(p: ModelProfile, library: ScannedModel[]) {
  const model = configurationModel(p, library);
  const caps = model?.capabilities;
  const reasoning =
    p.reasoning === "auto" ? caps?.reasoning ?? null : p.reasoning === "on";
  const levels =
    reasoning === false ? [] : [...new Set(caps?.reasoningEffortLevels || [])];
  const fallback = p.reasoningEffort ?? caps?.reasoningEffortDefault;
  const effortDefault = fallback && levels.includes(fallback) ? fallback : null;
  const sampling = Object.fromEntries(
    [
      ["temperature", p.temperature ?? model?.modelDefaults?.temperature],
      ["top_p", p.topP ?? model?.modelDefaults?.topP],
      ["top_k", p.topK ?? model?.modelDefaults?.topK],
      ["min_p", p.minP ?? model?.modelDefaults?.minP],
      [
        "repeat_penalty",
        p.repeatPenalty ?? model?.modelDefaults?.repeatPenalty,
      ],
    ].filter(([, v]) => typeof v === "number" && Number.isFinite(v))
  );
  return {
    reasoning,
    levels,
    effortDefault,
    sampling,
    toolCalls: caps?.toolCalls ?? null,
    toggle: reasoning !== false && caps?.thinkingToggle === true,
  };
}

/** Exports the whole enabled API catalog; model selection belongs to the client. */
export function connectionConfig(
  port: number,
  profiles: ModelProfile[],
  defaultContext: number,
  mode: ConnectionMode = "local",
  remoteUrl?: string | null,
  library: ScannedModel[] = [],
  tunnelPort = 18082
) {
  const enabled = profiles.filter((p) => p.enabled);
  const ids = enabled.map((p) => p.apiAlias);
  if (new Set(ids).size !== ids.length)
    throw new Error("API aliases must be unique.");
  if (!["local", "ssh", "lan"].includes(mode))
    throw new Error("Choose this computer, LAN, or SSH.");
  const api =
    mode === "lan"
      ? lanEndpoint(remoteUrl || "http://192.168.1.1:8083")
      : `http://127.0.0.1:${validPort(mode === "ssh" ? tunnelPort : port)}/v1`;
  const authenticated = mode === "lan";
  const ocModels = Object.fromEntries(
    enabled.map((p) => {
      const m = harnessMetadata(p, library);
      const context = profileContext(p, defaultContext, library);
      return [
        p.apiAlias,
        {
          name: p.name || p.apiAlias,
          ...(m.toolCalls === null ? {} : { tool_call: m.toolCalls }),
          ...(m.reasoning === null ? {} : { reasoning: m.reasoning }),
          ...(m.reasoning === true
            ? { interleaved: { field: "reasoning_content" } }
            : {}),
          ...(m.reasoning === true
            ? {
                reasoning_options: m.levels.length
                  ? [{ type: "effort", values: m.levels }]
                  : [],
              }
            : {}),
          ...(m.effortDefault
            ? { options: { reasoningEffort: m.effortDefault } }
            : {}),
          // llama.cpp maps "none" to enable_thinking=false before rendering.
          // It is a transport control, not an extra effort inferred from the model.
          ...(m.toggle && m.levels.length
            ? {
                variants: {
                  none: { reasoningEffort: "none" },
                },
              }
            : {}),
          modalities: { input: ["text"], output: ["text"] },
          cost: { input: 0, output: 0, cache_read: 0, cache_write: 0 },
          ...(context === null
            ? {}
            : { limit: { context, output: outputBudget(context) } }),
        },
      ];
    })
  );
  const opencode = JSON.stringify(
    {
      $schema: "https://opencode.ai/config.json",
      provider: {
        "h-studio": {
          npm: "@ai-sdk/openai-compatible",
          name: "hStudio",
          options: {
            baseURL: api,
            apiKey: authenticated ? "{env:H_STUDIO_API_KEY}" : "local",
          },
          models: ocModels,
        },
      },
    },
    null,
    2
  );
  const pi = JSON.stringify(
    {
      providers: {
        "h-studio": {
          baseUrl: api,
          api: "openai-completions",
          apiKey: authenticated ? "$H_STUDIO_API_KEY" : "local",
          ...(authenticated ? { authHeader: true } : {}),
          models: enabled.map((p) => {
            const m = harnessMetadata(p, library);
            const context = profileContext(p, defaultContext, library);
            const mapped = Object.fromEntries(
              PI_LEVELS.map((level) => [
                level,
                m.levels.includes(level) ? level : null,
              ])
            );
            return {
              id: p.apiAlias,
              name: p.name || p.apiAlias,
              ...(m.reasoning === null ? {} : { reasoning: m.reasoning }),
              ...(m.reasoning === true
                ? {
                    thinkingLevelMap: {
                      off: m.toggle && m.levels.length ? "none" : null,
                      ...mapped,
                    },
                  }
                : {}),
              compat: {
                supportsDeveloperRole: false,
                supportsReasoningEffort: m.levels.length > 0,
                maxTokensField: "max_tokens",
              },
              ...(Object.keys(m.sampling).length
                ? { samplingParams: m.sampling }
                : {}),
              input: ["text"],
              ...(context === null
                ? {}
                : { contextWindow: context, maxTokens: outputBudget(context) }),
              cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
            };
          }),
        },
      },
    },
    null,
    2
  );
  const curlFor = (
    alias: string,
    shell: "posix" | "powershell" = "posix"
  ) => {
    const p = enabled.find((p) => p.apiAlias === alias);
    if (!p) throw new Error("Select a model with API access enabled.");
    const payload = JSON.stringify({
      model: p.apiAlias,
      messages: [{ role: "user", content: "Hello." }],
      stream: true,
    });
    const quote =
      shell === "powershell"
        ? (value: string) => "'" + value.replaceAll("'", "''") + "'"
        : quoteShell;
    const lines = [
      `${
        shell === "powershell" ? `${quote(payload)} | curl.exe` : "curl"
      } ${quote(api + "/chat/completions")}`,
      "  -H 'Content-Type: application/json'",
      ...(authenticated
        ? [
            `  -H "Authorization: Bearer ${
              shell === "powershell"
                ? "$env:H_STUDIO_API_KEY"
                : "$H_STUDIO_API_KEY"
            }"`,
          ]
        : []),
      shell === "powershell"
        ? "  --data-binary '@-'"
        : `  --data-raw ${quote(payload)}`,
    ];
    return lines.join(shell === "powershell" ? " `\n" : " \\\n");
  };
  const storedProvider = JSON.parse(opencode);
  if (authenticated)
    delete storedProvider.provider["h-studio"].options.apiKey;
  const opencodeStoredKey = JSON.stringify(storedProvider, null, 2);
  return { api, profiles: enabled, opencode, opencodeStoredKey, pi, curlFor };
}
