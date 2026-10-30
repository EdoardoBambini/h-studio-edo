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

Settings → Memory protection keeps separate safeguards for dedicated video memory
and system RAM. A detected unified-memory device uses the physical RAM pool once;
the app does not display or count a second VRAM capacity for the same memory.
The Home cards and resource bars follow the detected device topology.

For a dedicated GPU, **VRAM reserve** is the free video-memory margin. Automatic
leaves 1 GiB, capped at a quarter of capacity on small GPUs. **GPU memory limit**
is an adapter-wide usage ceiling, including other applications on the adapter
used by the runner. Automatic is physical VRAM capacity minus the reserve;
explicit ceilings cannot exceed that amount. Other, unused adapters cannot
trigger a stop. Missing or invalid driver counters remain unavailable.

**System RAM reserve** applies independently, including during GPU inference.
Automatic leaves 10% of physical RAM, with a minimum 2 GiB capped at a quarter
on small systems. **Runner RAM limit** covers the owned router/model processes;
Automatic is physical RAM minus that reserve. On unified-memory devices these
controls are labelled as shared memory. They do not add GPU allocations again.

Each process is counted once: Linux thread entries are excluded before tracking
children, and PSS from owned `/proc/PID/smaps_rollup` apportions shared pages.
macOS uses the process's physical footprint, including memory charged through
Metal. RSS is a fallback; Windows uses per-process working sets. The system's
available-memory safeguard is measured independently of these process totals.

The guard checks every 250 ms. A threshold crossing stops the owned runner/model
tree and latches automatic retries off. An error toast appears once per stop;
an anchored application notice shows the reason and a Memory settings shortcut.
Its close control acknowledges the runner error without restarting it or
clearing the protective restart latch. An explicit Start provider is still required.
Settings remain editable, preserve unsaved drafts and need no administrator
access for these thresholds. Change the allocation/model/threshold, then use
Start provider. This is sampled protection: brief overshoots remain possible,
and it is not an OS allocation cap or a physical memory reservation.

Native fit uses the chosen VRAM reserve as its device margin, or 1024 MiB when
Automatic is selected, where automatic allocation parameters permit fitting.
Explicit context and layer counts stay fixed. A model can still fail to load
when its explicit allocation cannot fit.

Telemetry uses Metal `hasUnifiedMemory` on macOS, AMD's kernel Fusion capability
and global VRAM counters on Linux, and D3D12 UMA capability plus global WDDM
adapter counters on Windows. Per-process DXGI budgets and Metal's recommended
working-set size are not presented as physical VRAM usage/capacity. Unsupported
Linux GPU drivers and unavailable counters remain unknown; Windows hardware
execution is still unverified in this change.

This separation is consistent with other runners' treatment of dedicated and
shared memory; see [Ollama's scheduling implementation](https://github.com/ollama/ollama/blob/main/server/sched.go)
and [llama.cpp fitting](https://github.com/ggml-org/llama.cpp/blob/master/common/fit.h).
The app's stop thresholds are its own configurable policy.

## Home telemetry

The upper cards contain GPU/CPU utilization, generation rate and active slots.
System resources contains GPU VRAM and RAM, or a single unified-memory bar.
Unsupported GPU utilization/temperature/power fields are omitted rather than
shown as empty placeholders; known zero readings remain visible.

Linux reads device power from hwmon `power1_average`, with `power1_input` as a
fallback, converting microwatts to watts. Configured caps and rated maximums
are not consumption readings. AMD APU readings include CPU power and are labelled
SoC power. These driver measurements need no new administrator permissions.
The current macOS/Windows providers do not supply power/temperature readings;
missing fields stay absent. macOS powermetrics requires elevated access, and
no privileged helper or private sensor API is added solely for Home telemetry.
See [AMD sensor definitions](https://kernel.org/doc/html/latest/gpu/amdgpu/thermal.html#hwmon-interfaces).
