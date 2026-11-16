# Model metadata

`GET /v1/models` lists models and variants with API access enabled, using their saved API names. The same
response is available through loopback, authenticated LAN HTTP and SSH over
Tailscale.
Paths, draft paths, API keys and private headers are not included.

The provider owns its configured public loopback port. A Rust API layer returns
the exposed catalogue from saved configurations and model metadata, forwards text
inference to its private llama.cpp backend, and dispatches supported image jobs
to the image runtime. It preserves text SSE streaming and upstream errors. Stop
closes inference listeners and cancels local text/image work. Individual model
unloads leave the provider API online; requests can load models on demand.
Public model lists exclude configurations whose API access is disabled, while
hChat can still use those configurations through the owner’s private route.

Each model includes OpenAI-compatible `id`, `object`, `created` and `owned_by`.
Known fields additionally include:

| Field | Meaning |
| --- | --- |
| `name` | Configuration display name, falling back to its Model ID (the stored `apiAlias`). |
| `context_length`, `meta.n_ctx` | Known allocation for the selected profile. Auto is omitted until the loaded allocation is reported. |
| `meta.n_ctx_train` | The GGUF training context maximum, separate from profile allocation. |
| `meta.n_params`, `meta.n_embd`, `meta.architecture` | Header values when present. |
| `reasoning_effort_levels`, `reasoning_effort_default` | Verified chat-template domain and verified profile/model default. |
| `capabilities` | Known reasoning, thinking-toggle, effort, tool-call and image-input booleans. |
| `architecture` | Lists input and output modalities. A configured vision projector adds `image` to `input_modalities`. |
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

Reasoning domains follow request aliases and verified literal normalization in
template statement order. Exported levels are the canonical choices accepted by
an explicit rejecting guard, not model-name conventions or every alias accepted
as input. Unknown or ambiguous values remain unknown. A model scan republishes
changed header metadata atomically to both public and private catalogues, even
when saved configurations are unchanged. It preserves active responses, user
overrides, load policy and engine presets; unchanged catalogues are not swapped
merely because their `created` timestamp differs.

## Image generation

Exposed image configurations appear in the same `/v1/models` list. They declare
text input, image output, `image-generations` in the provider feature list and a
model-default `h_studio.model.imageSize` when known. They do not claim a text
context, reasoning or tool-call support. File paths and component receipts stay
private.

`POST /v1/images/generations` uses the selected configuration’s Model ID and
`prompt`, with optional `size` in `WIDTHxHEIGHT` format. Omit size or use `auto`
for the model default. The current endpoint generates one image (`n: 1`) and
returns its PNG in `data[0].b64_json`. Supported quality values are `auto` and
`standard`; choose dimensions with size. The image runtime and provider must be
available, and API access must be enabled for that configuration. The same LAN
key or SSH authentication used by the text gateway applies.

This endpoint does not expose an image-editing upload route. hChat’s local
attachment/editing workflow is separate and depends on the chosen image model.

## External connections

On Add/Save, the app requests `<base URL>/models`. For a base ending in `/v1`, it
may also try the sibling `/models` used by llama.cpp routers. Only an exact
matching `id` in the returned `data` or `models` list is inspected. A missing ID
never falls back to the first model and other entries are never imported.

The selected remote model is also refreshed when selected, while its chat is
visible every 60 seconds, when the window regains focus and before a request.
The owner shares a 30-second refresh cache and coalesces concurrent lookups for
that connection; no other model is imported. Chat sharing uses the same owner
path, so remote browser sessions receive the same updates.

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

A temporary lookup failure or identity-only response retains previously known
metadata. An authoritative response replaces old fields, including explicit
unknown/null values, so removed capabilities do not remain selectable. A context
entered manually is preserved; only provider-derived context follows refreshes.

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

When the local runtime reports an allocation failure after model loading, the
gateway returns an OpenAI-shaped `error` with type `out_of_memory`. This is
an HTTP error before streaming, or an SSE data event if the stream has begun.
With memory protection enabled, idle models unload and models serving requests
unload after those requests finish. The API stays online. Affected model
aliases return `503` with `Retry-After: 1` while they drain. Clients can send
a new request after recovery.

The gateway holds incomplete SSE data frames until their delimiter, so a model
socket ending halfway through JSON cannot corrupt an appended error event.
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

The provider can be online with no usable local configurations. Its API returns
an empty model list and healthy status without starting a text engine or
allocating model memory. Unknown public Model IDs return `404` with
`code: model_not_found`. This state does not trigger startup retries or prevent
hChat from using remote models.

An empty public list can also mean that valid local configurations have API access
disabled. Those configurations remain in the private lazy catalog for hChat;
turning off the last public exposure does not unload their models or remove the
private engine. Text weights still load only on an actual inference request or
an explicit owner-side Load action.

New valid configurations can be saved while the empty provider is online. The
app prepares their lazy catalog without preloading weights. Failed preparation
restores the previous settings and provider state; status reads stay responsive.

## Updating an online provider

Native inference-setting changes use the pinned router’s private preset reload.
New configurations stay unloaded and unchanged configurations keep their running
instances. Editing a loaded idle configuration’s inference settings unloads that
instance; the next request reloads it. Name and API-visibility edits prepare and
publish the public/private catalogs atomically without unloading models, pausing
admission or interrupting text/image requests. Removing the last exposure keeps
private hChat configurations and their loaded engines available.

The gateway tracks requests through the complete response stream. Inference-
setting edits, model association changes and removal remain blocked when they
affect an active, loading or unloading model. Unrelated requests can finish while
native catalog changes are applied. Requests that race a native catalog
transaction can receive `503` with `Retry-After: 1`; metadata-only edits do not
introduce that pause. Router management endpoints remain private. Passive
catalog/health reads do not activate models or postpone idle unloading.

Folders, disabled profiles and unrelated model files can be managed with the
provider online. File deletion first removes every primary, draft, projector, LoRA adapter, and shard dependency
from the catalog and releases idle mappings. Active dependencies block deletion.

Context, idle timeout, GPU layers/device and GPU fit headroom are hot-reloaded for
affected profiles under the same rules. The local API port, runtime executable
and Vulkan environment require stopping a running engine. These process settings
remain editable while only the empty API is online.

`memoryProtectionMode` is a persisted host setting: `off`, `relaxed`, `balanced`
(default), `strict` or `custom`. Presets set load budgets and retain stored
Custom values for later use. Off disables hStudio's budgets and recovery after
allocation failures. Updates reach the active owner, including before-login
mode, through the settings transaction. Affected active or loading models must
finish before changes to their fit margin. See
[memory protection](PROFILES.md#memory-protection) for the formulas and limits.
