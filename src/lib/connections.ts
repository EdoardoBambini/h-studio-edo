import type { ModelProfile, ScannedModel } from "./types";
export type ConnectionMode = "local" | "ssh" | "lan" | "direct";
export function outputBudget(context: number) {
  return Math.min(8192, Math.max(256, context - 1024));
}
export function profileContext(profile: ModelProfile, defaultContext: number) {
  const value = profile.contextSize ?? defaultContext;
  if (!Number.isInteger(value) || value < 512)
    throw new Error(`Invalid context for ${profile.apiAlias}`);
  return value;
}
function quoteShell(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}
const PI_LEVELS = ["minimal", "low", "medium", "high", "xhigh", "max"];
export function harnessMetadata(p: ModelProfile, library: ScannedModel[]) {
  const model = library.find((m) => m.path === p.modelPath);
  const caps = model?.capabilities;
  const reasoning =
    p.reasoning === "auto" ? (caps?.reasoning ?? null) : p.reasoning === "on";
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
    ].filter(([, v]) => typeof v === "number" && Number.isFinite(v)),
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
  lanUrl?: string | null,
  library: ScannedModel[] = [],
) {
  const enabled = profiles.filter((p) => p.enabled);
  const ids = enabled.map((p) => p.apiAlias);
  if (new Set(ids).size !== ids.length)
    throw new Error("API aliases must be unique.");
  const api =
    mode === "direct" || mode === "lan"
      ? (mode === "lan"
          ? lanUrl || "http://server.local:8083"
          : remoteUrl || "https://server.example:8443"
        )
          .replace(/\/+$/, "")
          .replace(/\/v1$/, "") + "/v1"
      : `http://127.0.0.1:${mode === "ssh" ? 18082 : port}/v1`;
  const authenticated = mode === "direct" || mode === "lan";
  const ocModels = Object.fromEntries(
    enabled.map((p) => {
      const m = harnessMetadata(p, library);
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
          limit: {
            context: profileContext(p, defaultContext),
            output: outputBudget(profileContext(p, defaultContext)),
          },
        },
      ];
    }),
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
    2,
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
            const mapped = Object.fromEntries(
              PI_LEVELS.map((level) => [
                level,
                m.levels.includes(level) ? level : null,
              ]),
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
              contextWindow: profileContext(p, defaultContext),
              maxTokens: outputBudget(profileContext(p, defaultContext)),
              cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
            };
          }),
        },
      },
    },
    null,
    2,
  );
  const curlFor = (alias: string) => {
    const p = enabled.find((p) => p.apiAlias === alias);
    if (!p) throw new Error("Select an enabled API profile.");
    const payload = JSON.stringify({
      model: p.apiAlias,
      messages: [{ role: "user", content: "Hello." }],
      stream: true,
    });
    return `curl ${quoteShell(
      api + "/chat/completions",
    )} \\\n  -H 'Content-Type: application/json' \\\n${
      authenticated
        ? `  -H "Authorization: Bearer $LLAMA_DECK_API_KEY" \\\n`
        : ""
    }  -d ${quoteShell(payload)}`;
  };
  return { api, profiles: enabled, opencode, pi, curlFor };
}
