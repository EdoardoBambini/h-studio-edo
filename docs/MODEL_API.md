# Model metadata

`GET /v1/models` lists enabled API profiles with the existing aliases. The same
response is available through loopback, authenticated LAN HTTP and SSH over
Tailscale.
Paths, draft paths, API keys and private headers are not included.

The runner owns its configured public loopback port. A Rust API layer returns
the catalogue from profile settings and GGUF headers and forwards other requests
to the owned llama.cpp process on an internal loopback port. It preserves SSE
streaming and upstream errors. Stop, process exit and memory protection release
the catalogue listener with the runner. Model discovery does not load weights;
the existing request-triggered loading and idle/sleep policies remain unchanged.

Each model includes OpenAI-compatible `id`, `object`, `created` and `owned_by`.
Known fields additionally include:

| Field | Meaning |
| --- | --- |
| `name` | Profile display name, falling back to its API alias. |
| `context_length`, `meta.n_ctx` | Profile context, resolved against the app default and model limit. |
| `meta.n_ctx_train` | The GGUF training context maximum, separate from profile allocation. |
| `meta.n_params`, `meta.n_embd`, `meta.architecture` | Header values when present. |
| `reasoning_effort_levels`, `reasoning_effort_default` | Verified chat-template domain and verified profile/model default. |
| `capabilities` | Known reasoning, thinking-toggle, effort and tool-call booleans. |
| `h_studio.schema_version` | Extension version, currently `1`. |
| `h_studio.model` | Structured context, capabilities, sampling defaults, architecture, quantization and parameter count. |

The `h_studio.model` extension uses the app's camelCase metadata fields:
`contextTokens`, `modelContextTokens`, `capabilities`, `defaults`, `architecture`,
`quantization` and `parameterCount`. Unknown scalar fields are null and unknown
top-level compatibility fields are omitted. Sampling defaults combine explicit
profile overrides with values actually present in the GGUF. No conventional
reasoning levels or model defaults are guessed. These extra fields extend the
model-list response; clients must opt into reading them. Generic OpenAI clients
are not required to interpret context or reasoning extensions.

## External connections

On Add/Save, the app requests `<base URL>/models`. For a base ending in `/v1`, it
may also try the sibling `/models` used by llama.cpp routers. Only an exact
matching `id` in the returned `data` or `models` list is inspected. A missing ID
never falls back to the first model and other entries are never imported.

The reader accepts the versioned hStudio extension and explicit compatible
fields: `context_length`, `context_window`, `max_model_len`, `meta.n_ctx`,
`meta.n_ctx_train`, reasoning-effort arrays/defaults, capability booleans and
`supported_parameters`. Runtime/profile context wins over a training maximum;
when only the latter is published it supplies the declared model limit. A user
can set a smaller runtime limit manually. Missing levels stay unknown even when
the provider declares reasoning support. Explicitly false capabilities and
malformed effort domains do not create choices.

The lookup uses the saved API key and custom headers. Credentials omitted from
an edit are retained only when the scheme, host and port stay the same. It
verifies TLS, disables redirects and environment proxies,
limits responses to 2 MiB and completes within six seconds. It calls no props,
tokenizer, completion or load route. An unsupported/unreachable catalogue leaves
the saved manual connection usable. Manual context values take precedence;
automatic values and metadata are cleared when the endpoint or model ID changes,
then populated from that new model if available. Metadata never enters a system
prompt or becomes executable options.

Sampling metadata is retained, while generation continues to use the provider's
own defaults. Reasoning effort is sent only when explicitly selected and listed
as supported. Provider metadata contains no copied secrets.

Compatibility references: [llama.cpp model-list API](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md#get-v1models-openai-compatible-model-info-api)
and the repository's pinned `b11889` server documentation. The versioned
`h_studio` extension is specific to this app, rather than a universal reasoning
metadata standard.
