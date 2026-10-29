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

The app default is **32,768 tokens**. New profiles use **App default**, capped at
that model's declared limit when it is smaller. A profile's `null` context means
inherit the app setting; a positive profile value is an explicit allocation.

**Model limit** uses the full context declared by that model. In Settings it is
stored as `contextSize: 0` and resolves separately for every model; the same
option is available in profiles. The selector has one Model limit option, not a
second fixed-number duplicate. Saved explicit allocations, including an explicit
Model limit policy, remain unchanged.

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


## Memory protection

Settings → Memory protection controls the system RAM margin and runner RAM limit.
Automatic protection leaves roughly 10% of RAM, with a minimum 2 GiB on ordinary
desktops and a maximum quarter of total RAM on small machines. The automatic
runner budget is total physical RAM minus that margin. An explicit limit cannot
raise the budget above the remaining physical RAM.

The runner monitors its own model process tree every 250 ms. Crossing the RAM
budget or exhausting the system margin stops that owned tree and shows the
reason. The service does not immediately restart it; change the allocation or
model, then use Start runner. No administrator access is needed for this guard.
An error notification appears once per stop, and a persistent notice on every
page shows the reason and a Memory settings shortcut. Settings remain editable;
the shortcut preserves any existing unsaved draft.
It is sampled protection and can temporarily overshoot, not a hard operating-system
allocation cap or physical reservation. Other applications remain unrestricted.

Native fit is enabled with a 1 GiB device margin where automatic allocation
parameters permit it. Explicit profile overrides are preserved. On Linux, devices
opened by the runner also get emergency VRAM monitoring when DRM exposes their
memory counters. Dedicated GPU telemetry is not invented on macOS or Windows;
macOS unified memory remains covered by the RAM guard.
