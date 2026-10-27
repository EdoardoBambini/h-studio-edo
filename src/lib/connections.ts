import type { ModelProfile } from "./types";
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
/** Exports the whole enabled API catalog; model selection belongs to the client. */
export function connectionConfig(
  port: number,
  profiles: ModelProfile[],
  defaultContext: number,
  mode: ConnectionMode = "local",
  remoteUrl?: string | null,
  lanUrl?: string | null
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
    enabled.map((p) => [
      p.apiAlias,
      {
        name: p.name || p.apiAlias,
        tool_call: true,
        ...(p.reasoning === "auto" ? {} : { reasoning: p.reasoning === "on" }),
        limit: {
          context: profileContext(p, defaultContext),
          output: outputBudget(profileContext(p, defaultContext)),
        },
      },
    ])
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
          models: enabled.map((p) => ({
            id: p.apiAlias,
            name: p.name || p.apiAlias,
            ...(p.reasoning === "auto"
              ? {}
              : { reasoning: p.reasoning === "on" }),
            input: ["text"],
            contextWindow: profileContext(p, defaultContext),
            maxTokens: outputBudget(profileContext(p, defaultContext)),
            cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
          })),
        },
      },
    },
    null,
    2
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
      api + "/chat/completions"
    )} \\\n  -H 'Content-Type: application/json' \\\n${
      authenticated
        ? `  -H "Authorization: Bearer $LLAMA_DECK_API_KEY" \\\n`
        : ""
    }  -d ${quoteShell(payload)}`;
  };
  return { api, profiles: enabled, opencode, pi, curlFor };
}
