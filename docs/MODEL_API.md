# Model metadata

`GET /v1/models` lists enabled API profiles with the existing aliases. The same
response is available through loopback, authenticated LAN HTTP and SSH over
Tailscale.
Paths, draft paths, API keys and private headers are not included.

The runner owns its configured public loopback port. A Rust API layer returns
the catalogue from profile settings and GGUF headers and forwards other requests
to the owned llama.cpp process on an internal loopback port. It preserves SSE
streaming and upstream errors. Stop, process exit and an emergency memory stop
release the catalogue listener with the engine. A protective model unload keeps
the API online. Model discovery does not load weights;
the existing request-triggered loading and idle/sleep policies remain unchanged.

Each model includes OpenAI-compatible `id`, `object`, `created` and `owned_by`.
Known fields additionally include:

| Field | Meaning |
| --- | --- |
| `name` | Profile display name, falling back to its API alias. |
| `context_length`, `meta.n_ctx` | Known allocation for the selected profile. Auto is omitted until the loaded allocation is reported. |
| `meta.n_ctx_train` | The GGUF training context maximum, separate from profile allocation. |
| `meta.n_params`, `meta.n_embd`, `meta.architecture` | Header values when present. |
| `reasoning_effort_levels`, `reasoning_effort_default` | Verified chat-template domain and verified profile/model default. |
| `capabilities` | Known reasoning, thinking-toggle, effort and tool-call booleans. |
| `h_studio.schema_version` | Extension version, currently `1`. |
| `h_studio.provider` | Versioned provider identity and explicitly supported features. |
| `h_studio.runtime.state` | Current model state, when reported by the provider. |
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

Compatibility reference: the pinned [llama.cpp b12167 model-list API](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/tools/server/README.md#get-v1models-openai-compatible-model-info-api).
The versioned
`h_studio` extension is specific to this app, rather than a universal reasoning
metadata standard.

## Provider capabilities and model lifecycle

hStudio publishes `h_studio.provider` with `id: "h-studio"`, `protocolVersion: 1`
and `features: ["model-load-status", "input-tokens", "prompt-progress", "token-progress"]`. Clients match the selected
model's versioned metadata, never its display name or a user-entered provider ID.
The identity is a capability declaration, not an authentication credential.
Older hStudio metadata can identify the provider without declaring these features.

For model-load-status, `GET /v1/models` reads the internal router's state and
publishes only the matching exposed profile's `h_studio.runtime.state`:
`loaded`, `loading`, `unloaded`, `sleeping` or `unloading`. This read does not load
a model. Router arguments, paths and unexposed profiles stay private.

The chat observes this state only to display a standalone loading/ready step
when an actual submitted turn wakes a model. Selecting a model, opening a chat
or editing an external connection does not activate it. These display-only steps
are excluded from model requests and compaction summaries.

For Auto context, loaded children contribute their actual `/props` allocation to
`context_length`, `meta.n_ctx` and `h_studio.model.contextTokens`. The separate
training maximum remains `modelContextTokens` / `meta.n_ctx_train`. Reading the
catalog uses `autoload: false` and never wakes an unloaded model.
An active hChat turn refreshes this allocation for a verified hStudio model,
including after a reload changes it. Provider-derived values follow the current
allocation; a manual client limit is capped at that allocation and remains in
effect when smaller.

The `prompt-progress` capability permits `return_progress: true` on an inference
request. Stream events can include native `prompt_progress.total`, `.cache` and
`.processed`. Processed already includes cache; percentage is processed / total,
not (cache + processed) / total. Clients must tolerate absent progress events.

The `token-progress` capability permits `timings_per_token: true`. Native stream
events can include `timings.predicted_n`, the cumulative generated-token count
for this request. It includes reasoning and structured tool output. This is
live context telemetry, not a replacement for final `usage` billing fields.
Missing progress falls back to an explicitly estimated count; clients must not
add successive snapshots together or add them to `usage.completion_tokens`.

## Memory recovery and streaming errors

A persistent, noncritical memory excursion can unload a model while leaving the
provider API online. A generation interrupted by a confirmed protective unload
receives an OpenAI-shaped `error` with type `memory_pressure`. Queued requests
are distinguished from forwarded attempts; an earlier interruption cannot
poison a later generation. Requests which omit a resolvable model alias are not
interrupted merely because a different model was unloaded. No inference request
or tool action is replayed.

The gateway holds incomplete SSE data frames until their delimiter, so a model
socket ending halfway through JSON cannot corrupt the protective error event.
Complete metadata/comment lines may pass before buffered data within the same
event; dispatch semantics are unchanged. Ordinary EOF retains compatibility
with providers which omit their final blank line.

SSE data uses the same 8 MB (8,000,000-byte) assembled-event limit as hChat,
including joined newlines across `data:` lines. Incomplete physical lines are
bounded separately with room for the SSE prefix. Total response length remains
unlimited by this safeguard; non-streaming response bodies are not given a new
size cap. A stream transport failure or oversized event yields
`upstream_stream_error` after earlier complete events. It never turns pending
text into executable tools.
This extension is advertised only by hStudio's bundled compatible provider.

Model management stays on authenticated desktop/service or paired-chat control
channels. Neither `/models/load` nor `/models/unload` is exposed as an inference
endpoint on LAN or through the harness tunnel.

The input-tokens feature supports `POST /v1/chat/completions/input_tokens` on
loopback and authenticated inference endpoints. Passive estimates use
`autoload: false`; an active submitted turn may use `autoload: true`. Existing
idle unloading remains unchanged. An external hStudio connection uses the same
capability checks, saved authentication and lifecycle display as an internal model.

## Empty provider

The provider can be online with no exposed profiles. Its API returns an empty
model list and healthy status without starting llama.cpp or allocating model
memory. Inference requests return `404` with `code: model_not_found` and an
explanation that a profile must be exposed. This state does not trigger startup
retries or prevent remote chat with external models.

The first exposure can be saved while the empty provider is online. The app
starts the router without loading weights; an inference request still triggers
model loading. If that transition fails, the empty provider and previous settings
are restored, including a runtime that exits during startup. Status reads remain
responsive while the runtime is prepared.

## Updating an online provider

Profile changes use the pinned router's private preset reload. New profiles stay
unloaded, unchanged profiles keep their running instances, and display-name
changes only update API metadata. Changing or removing a loaded, idle profile
unloads that instance; the next inference request loads it again. Removing the
last exposure stops the engine and keeps the empty API online at the same port.

The gateway tracks requests through the complete response stream. It rejects a
change affecting an active request, loading model or unloading model. Requests
for unrelated aliases can finish while their neighbours are updated. New model
requests during the short catalog transaction receive `503` and `Retry-After: 1`.
Router management endpoints are private and cannot be called through inference
endpoints. Passive catalog/health reads do not activate models or postpone idle
unloading.

Folders, disabled profiles and unrelated model files can be managed with the
provider online. File deletion first removes every primary/draft/shard dependency
from the catalog and releases idle mappings. Active dependencies block deletion.

Context, idle timeout, GPU layers/device and GPU fit headroom are hot-reloaded for
affected profiles under the same rules. Memory protection updates its existing
monitor; a threshold that would already stop the current provider is rejected
without changing the saved policy. The local API port, runtime executable and
Vulkan environment require stopping a running engine. These process settings
remain editable while only the empty API is online.

`memoryProtectionMode` is a persisted host setting: `off`, `relaxed`, `balanced`
(default), `strict` or `custom`. Presets ignore stored Custom thresholds. Off
removes reserve-based startup checks and all sampled RAM/VRAM safety
stops while retaining process-tree cleanup and normal Stop behavior. Updates
reach the active owner, including before-login mode, through the existing settings
transaction. A custom protection fit margin returns to the engine baseline when
disabled; affected active/loading models must finish before changing that margin.
Enabling protection or changing its effective budgets validates current memory
usage before committing. Stored Custom values can be edited under a preset
without changing active budgets. See [memory protection](PROFILES.md#memory-protection)
for the formulas and limits.
