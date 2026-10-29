# Models, API profiles and defaults

**Models** are local GGUF files discovered in chosen folders. **API profiles**
refer to those files and hold the alias and runtime options served to clients.
Enabling a profile publishes its alias in `/v1/models`; adding a model file alone
does not expose it. A single model can have several profiles without copying its
weights, for example a long-context profile and a DFlash profile.

Create a profile from a model's **+ Add profile** action or from **API profiles →
Create profile**, then choose a model. The raw model row has no exposure switch
or singular “Edit profile” action. Edit or enable the specific profile instead.
A draft model belongs to the profile that uses it; it is not selected as a separate
chat model in a coding client.

## Context allocation

The default is **Model maximum**. Each profile independently uses the context
declared in its GGUF header; a 4,096-token model and a 262,144-token model do not
share an arbitrary global cap. New profiles inherit this policy. Settings stores
the policy as `contextSize: 0`, matching llama.cpp's native `--ctx-size 0`
semantics. Profile `null` means inherit the app policy; a profile can also choose
**Model maximum** explicitly while the app uses a smaller global allocation.

Previously saved positive app and profile allocations remain explicit choices.
An existing 32,768-token setting is not silently replaced because it may have
been deliberately chosen for memory constraints. Choose **Model maximum** in
Settings to opt existing inherited profiles into the new policy.

The editor and model-file memory estimates use the same resolved context.
Harness exports advertise that profile allocation, not a fabricated number.
When the header has no usable context limit, the engine resolves its allocation
at load time and exports omit an unknown numeric context until it is known.

Larger context increases working memory and KV-cache requirements; the maximum
does not improve short answers or guarantee that the model fits this computer.
Select a smaller profile allocation if needed. Use the actual
allocated context in the client, not the maximum advertised by the model. The app
uses one main profile resident at a time; a request for another alias can evict it.

## Sampling defaults

The GGUF may encode defaults in `general.sampling.temp`, `top_p`, `top_k`,
`min_p` and `penalty_repeat`. The editor displays available values with their
GGUF source. Metadata availability varies; an absent value is explicitly unknown,
not a model-specific recommendation. Consult the publisher's model card when a
model needs particular inference settings not encoded in its GGUF.

With no profile override, llama.cpp reads model sampling metadata where supported,
then falls back to its engine defaults. The single **Model default** switch is on for new profiles: values remain
readable but cannot be edited. Turn it off to customize sampling and store
explicit per-profile values. A value supplied in the client's request takes
priority. Sliders explain effects such as randomness and candidate filtering;
more randomness or a stronger filter is not universally better quality.

## Reasoning and request priority

Reasoning effort in a profile is an optional **fallback**, not a restriction on
the client. “From request/model” omits it. For a supporting chat template, the
client can send the effort for each request; that value supersedes the profile.
Models and templates do not all recognize the same effort labels. The app extracts capabilities from the GGUF chat template without executing it. Effort levels are accepted only from explicit literal membership guards that immediately reject unsupported values; comments, examples, loose comparisons and dynamic lists do not establish a domain. A literal default is exported only when consistent with the extracted domain. Unknown capability stays unknown. Known effort lists also guide the profile fallback selector.

This precedence follows the pinned llama.cpp implementation: CLI effort populates
default template arguments, request template arguments override those defaults,
and the request's top-level `reasoning_effort` then takes precedence. GGUF sampling
metadata is used for parameters not explicitly set. Runtime source revision and
upstream URL are recorded in `runtime.lock.json`.

## Idle unloading

Inference defaults includes **Unload idle models**, set to one minute by default; Never disables it. The timeout starts only when inference work is idle: prompt processing, reasoning and generation keep the model active, including non-streaming requests. Unloading releases model weights and KV cache while the runner remains available; the next inference request reloads the model. Dashboard polling does not keep an idle model loaded.
