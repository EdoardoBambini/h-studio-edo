import type { ModelProfile, ScannedModel, RemoteHealthCheck } from "./types";
import { resolveModelContext } from "./modelContext";
export type ConnectionMode = "local" | "ssh" | "direct";
export function connectionHealthChecks(
  health?: RemoteHealthCheck
): [string, boolean | null][] {
  return [
    ["Listener", health?.listenerReady ?? null],
    ["TLS certificate", health?.tlsTrusted ?? null],
    ["Client address in certificate", health?.advertisedHostMatches ?? null],
    ["API key", health?.authenticationValid ?? null],
    ["Inference API", health?.upstreamReady ?? null],
  ];
}
export function connectionHealthPassed(
  health: RemoteHealthCheck | null | undefined
): boolean {
  return (
    !!health &&
    health.transport === "https" &&
    !health.error &&
    connectionHealthChecks(health).every(([, value]) => value === true)
  );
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
    library.find((m) => m.path === profile.modelPath)
  );
}
/** Do not export credentials, alternate paths, or plaintext remote endpoints. */
export function secureRemoteEndpoint(value: string): string {
  const parsed = new URL(value);
  if (
    parsed.protocol !== "https:" ||
    parsed.username ||
    parsed.password ||
    parsed.search ||
    parsed.hash ||
    !["", "/", "/v1", "/v1/"].includes(parsed.pathname)
  ) {
    throw new Error(
      "Network access requires an HTTPS URL without credentials, query parameters or an extra path."
    );
  }
  return parsed.origin + "/v1";
}
export function sshTunnelCommand(port: number, destination: string) {
  // Quote an argument, never interpolate shell syntax or permit SSH options as a destination.
  if (
    !destination ||
    destination.startsWith("-") ||
    /[\r\n\0]/.test(destination)
  )
    throw new Error("Enter an SSH destination such as user@server.local.");
  return `ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -L 127.0.0.1:18082:127.0.0.1:${port} -- ${quoteShell(
    destination
  )}`;
}
function quoteShell(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}
const PI_LEVELS = ["minimal", "low", "medium", "high", "xhigh", "max"];
export function harnessMetadata(p: ModelProfile, library: ScannedModel[]) {
  const model = library.find((m) => m.path === p.modelPath);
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
  _legacyLanUrl?: string | null,
  library: ScannedModel[] = []
) {
  const enabled = profiles.filter((p) => p.enabled);
  const ids = enabled.map((p) => p.apiAlias);
  if (new Set(ids).size !== ids.length)
    throw new Error("API aliases must be unique.");
  if (!["local", "ssh", "direct"].includes(mode))
    throw new Error("Unencrypted network access is no longer supported.");
  const api =
    mode === "direct"
      ? secureRemoteEndpoint(remoteUrl || "https://server.example:8443")
      : `http://127.0.0.1:${mode === "ssh" ? 18082 : port}/v1`;
  const authenticated = mode === "direct";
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
        "llama-deck": {
          npm: "@ai-sdk/openai-compatible",
          name: "Llama Deck",
          options: {
            baseURL: api,
            apiKey: authenticated ? "{env:LLAMA_DECK_API_KEY}" : "local",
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
        "llama-deck": {
          baseUrl: api,
          api: "openai-completions",
          apiKey: authenticated ? "$LLAMA_DECK_API_KEY" : "local",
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
    shell: "posix" | "powershell" = "posix",
    useManagedCa = false
  ) => {
    const p = enabled.find((p) => p.apiAlias === alias);
    if (!p) throw new Error("Select an enabled API profile.");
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
                ? "$env:LLAMA_DECK_API_KEY"
                : "$LLAMA_DECK_API_KEY"
            }"`,
          ]
        : []),
      ...(authenticated && useManagedCa
        ? ["  --cacert 'llama-deck-ca.crt'"]
        : []),
      shell === "powershell"
        ? "  --data-binary '@-'"
        : `  --data-raw ${quote(payload)}`,
    ];
    return lines.join(shell === "powershell" ? " `\n" : " \\\n");
  };
  const storedProvider = JSON.parse(opencode);
  if (authenticated)
    delete storedProvider.provider["llama-deck"].options.apiKey;
  const opencodeStoredKey = JSON.stringify(storedProvider, null, 2);
  return { api, profiles: enabled, opencode, opencodeStoredKey, pi, curlFor };
}
