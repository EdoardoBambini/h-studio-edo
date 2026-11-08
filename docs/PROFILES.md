# Models, API profiles and defaults

**Models** are local GGUF files discovered in chosen folders. **API profiles**
refer to those files and hold the alias and runtime options served to clients.
Enabling a profile publishes its alias in `/v1/models`; adding a model file alone
does not expose it. A single model can have several profiles without copying its
weights, for example a long-context profile and a DFlash profile.

Create a profile from a model's **Create API profile** menu action or from **API profiles →
Create profile**, then choose a model. The raw model row has no exposure switch
or singular “Edit profile” action. Edit or enable the specific profile instead.
A draft model belongs to the profile that uses it; it is not selected as a separate
chat model in a coding client.

## Context allocation

The provider default is **Auto**. New profiles use **Provider default**. Auto
lets the native engine fit the context to available memory at model loading;
it is not a fixed token allocation or a request for the model maximum. The
fitted allocation is reported after loading and must be used by clients.

A profile's `null` context inherits Settings. The reserved `contextSize: 1`
represents Auto internally and is never advertised as a one-token context.
A fixed numeric allocation starts at 512 tokens and remains explicit; inherited
fixed defaults are capped at smaller declared model limits.

**Model limit** requests the full context declared by that model. It is stored
as `contextSize: 0` and resolves separately for every model. It remains fixed
when fitting is enabled for automatic GPU-layer placement. Saved explicit
allocations, including Model limit, remain unchanged.

The editor and model-file memory estimates use the same resolved context.
Harness exports advertise that profile allocation, not a fabricated number.
When the header has no usable context limit, the engine resolves its allocation
at load time and exports omit an unknown numeric context until it is known.

Larger context increases working memory and KV-cache requirements; the maximum
does not improve short answers or guarantee that the model fits this computer.
Select a smaller profile allocation if needed. Use the actual
allocated context in the client, not the maximum advertised by the model. The provider may retain multiple profiles within its configured loaded-model
limit; a request can evict an idle profile when space is needed.

## Residency and provider controls

The provider status opens **Provider control panel**. Start/Stop controls inference;
stopping it does not cancel hChat work using a remote provider. Explicit Quit
still closes its ordinary background owner; closing to the tray leaves the app
running. Provider before login retains its registered owner.
The panel lists API profiles, model states, active requests, actual allocated
context and an approximate idle countdown when the last request completion is
known. Polling these details never wakes a model or resets its idle timer.

Home represents multiple ready profiles together. Its cumulative throughput
combines their token counters and compute time; request counts are summed.
Missing measurements remain unknown, rather than being treated as zero. Slot
activity is still checked for each model separately.

**Maximum loaded models** is an upper capacity, initially two profiles. The bundled native
router uses LRU eviction of idle models to make room. The selected memory
protection preset and available capacity guide automatic placement. Off keeps
ordinary native fitting. Placement targets are not OS memory caps.
A custom engine is not assumed to support the bundled router's new flags.

Metal reports a per-process working-set allowance, and native CPU scheduling
assumes unlimited host memory. For CPU/Metal profiles,
co-residence additionally requires native maximum/effective measurements to fit
within the current shared-memory headroom and process budget. When that cannot
be established, an idle peer is released first; an active peer is allowed to
finish. Explicit context values stay fixed; dedicated GPU placement retains native
scheduling. Capacity therefore does not guarantee that two models fit at once.

**Load** and **Unload** are optional explicit controls. Selecting a model or opening
a chat still does not load it. Unload never interrupts an active generation;
Stop provider asks for confirmation when models or generations are present.
A manual load can retry once only after a correlated, current allocation failure
with automatic context and layers, fitting enabled, and only after releasing
confirmed idle peers.
Inference requests are never replayed by this retry, including requests that
could run tools. Unknown load failures and fixed allocations are not rewritten
or silently reduced.

## Device placement and persistent selections

Provider defaults, primary profiles and draft profiles share the device selector.
Auto keeps the existing backend recommendation; a profile can inherit its provider
default, and a draft can inherit the primary model's device. GPU layers and device
selection remain separate controls. See [GPU compatibility](GPU_COMPATIBILITY.md)
for backend requirements and CPU fallback.

An explicit selection stores the runtime's current device ID and, when available,
a separate persistent identifier. The app resolves that identifier back to the
current runtime ID before generating startup or updated catalog presets. A change
from `Vulkan0` to `Vulkan1` therefore need not change the selected physical adapter.
The same resolution applies independently to the provider default, primary model
and auxiliary model. It does not rewrite the saved settings during a read or start.

The pinned engine reports PCI addresses for supporting backends. Those addresses
also correlate representations of the same adapter across backends; the saved
selection remains backend-specific. An ambiguous PCI address, such as one shared
by several logical devices in the same backend, is not treated as a unique
instance identifier. Missing UUIDs are not invented.

On Apple Silicon, an exact OS-confirmed name can identify the sole built-in
unified-memory Metal GPU as a logical target. This requires one Metal device and
one matching OS device; it is not a hardware UUID or a cross-backend PCI identity.
Multiple devices, duplicate names and unconfirmed topology do not qualify. Metal's
temporary IORegistry identifier is not saved as a permanent hardware identity.

If a saved identifier cannot be matched uniquely, the selector shows Unavailable
and startup does not substitute whichever GPU now has the old runtime ID. Choose
another device or Auto. Choices without a supported persistent identifier keep
their literal runtime ID; custom executable overrides retain their engine's own
device and Auto behavior.

The packaged engine's GPU checks run in an isolated process using a generated
roughly 40 KiB synthetic GGUF. They exercise initialization, offload, prompt evaluation
and decoding, then check the output against expected numerical results. No user
model is opened, and no API profile or chat is created for the check. The synthetic
workload is a basic compatibility check, not certification of every quantization,
Flash Attention configuration or real model allocation.

Successful checks are cached in the owner process for five minutes; other results
have a fifteen-second retry window. Runtime/module files, OS GPU inventory,
visibility variables and relevant device tweaks contribute to the cache key.
Selector refreshes reuse the active provider's recorded device report rather than
running another workload alongside it. Hot catalog updates use that same report.

Insufficient memory, busy devices and workload timeouts are inconclusive. They do
not disable an installed device or force Auto to CPU. Concrete unsupported-kernel
or invalid-result failures exclude a device from Auto and are reported. Publishing
a newly installed acceleration component requires a completed successful check;
an inconclusive result leaves the existing provider component in place.

Selecting a profile or opening a chat still does not load its model. User models
load on an inference request; idle unloading and memory-protection policies are
unchanged by device verification.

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

## Auxiliary roles and speculative decoding

Profile creation inspects bounded GGUF metadata and the tensor directory. It
distinguishes complete language models, embedding/encoder models, projectors,
adapters and dedicated drafts. A Qwen model with embedded MTP weights is still a
primary model; an MTP-only head is auxiliary. File names provide fallback hints,
not proof of role. An ordinary small language model can also serve as a draft.

Choose **Draft**, **DFlash**, **MTP** or **EAGLE3** for the matching helper. Pair
validation checks known architecture, hidden widths, extraction layers and token
assignments, with the separate EAGLE3 vocabulary-mapping rules. Unknown metadata
does not certify a pair: the native runtime still performs its final load checks.
Primary and helper files may live in different scanned folders.

Removed repacked tensor formats such as `Q4_0_8_8` and `IQ4_NL_8_8` are rejected
before inference. Obtain standard `Q4_0`/`IQ4_NL` or another supported conversion;
renaming a file does not convert it. All shards of a configured split model are
checked, with per-file and aggregate header budgets.

## Idle unloading

Provider defaults includes **Unload idle models**, set to one minute by default; Never disables it. The timeout starts only when inference work is idle: prompt processing, reasoning and generation keep the model active, including non-streaming requests. Unloading releases model weights and KV cache while the runner remains available; the next inference request reloads the model. Dashboard polling does not keep an idle model loaded.


## Memory protection

Settings → Memory protection uses one selector: **Off**, **Relaxed**,
**Balanced** (default), **Strict** and **Custom**. Apply the choice with Save
changes. Presets configure both system RAM and dedicated video-memory safeguards.
Their resolved budgets are shown without editable thresholds; Custom exposes the
four reserve/limit controls. Changing presets keeps saved Custom values intact
and ignores them until Custom is selected again.

Off removes the profile's load budgets, memory recovery and protective stops.
Physical placement checks, resource monitoring, idle unloading, ordinary native
fitting and OS/driver limits continue.

The following thresholds apply while protection is enabled. A detected unified-memory device uses the physical RAM pool once;
the app does not display or count a second VRAM capacity for the same memory.
The Home cards and resource bars follow the detected device topology.

| Preset | Provider RAM budget: first 16 GiB / remaining RAM | Free system RAM reserve | Free device-memory reserve |
| --- | --- | --- | --- |
| Relaxed | 85% / 90% | 0 | 0 |
| Balanced | 75% / 85% | 2 GiB | 1 GiB |
| Strict | 65% / 85% | 4 GiB | 2 GiB |

Reserves are capped at a quarter of the relevant pool on small devices. The RAM
budget never exceeds total RAM minus its reserve. Dedicated GPU usage is capped
at physical VRAM minus its device reserve. The layered RAM formulas and Apple
AutoFit reserve values were verified in LM Studio 0.4.28+2's shipped guardrail
module. Applying the device margins to dedicated VRAM and retaining hStudio's
sampled recovery policy are hStudio design choices.

Custom supports Auto or a manual value for each control. Auto system reserve is
10% of physical RAM with a minimum 2 GiB, capped at a quarter. Auto provider RAM
limit uses the Balanced layered formula within the reserve. Auto VRAM reserve
is 1 GiB, capped at a quarter; Auto GPU memory limit is VRAM minus the reserve.
Manual limits are also capped by their pool's reserve. Preset Relaxed reserves
of zero are actual zero margins, not Custom's Auto sentinel.
On unified Metal devices, Custom uses a 1 GiB device-fitting margin independently
of any stored dedicated-VRAM settings; the editable RAM/shared-memory controls
govern that pool. Presets use their selected device margins there.

GPU limits cover all usage on adapters used by the provider, including the
desktop and other applications; unused adapters cannot trigger a stop. Missing
or invalid driver counters remain unavailable. The provider RAM limit covers
owned router/model processes. On unified-memory devices controls use the shared
pool without adding GPU allocations again.

Each process is counted once: Linux thread entries are excluded before tracking
children, and PSS from owned `/proc/PID/smaps_rollup` apportions shared pages.
macOS uses the process's physical footprint, including memory charged through
Metal. RSS is a fallback; Windows uses per-process working sets. The system's
available-memory safeguard is measured independently of these process totals.

The guard checks every 250 ms. A small noncritical excursion gets up to two
seconds to settle. If it persists, hStudio first tries to unload a model,
preferring an idle resident model. A sleeping model has already released its
weights and cache, so its process is only a fallback when no resident candidate
can be released. The provider API stays available during this recovery. An
interrupted generation receives an explicit memory-protection error; its request
and tool calls are never replayed. If the pressure remains five seconds
after the first crossing, or memory is already critically low / substantially
over budget, the guard stops the owned engine/model tree and latches automatic
restarts off. The app, saved chats and settings remain available. An explicit
Start provider is required after that emergency stop. Acknowledging its error
does not bypass the restart latch.

These are sampled safeguards, not an OS allocation cap or a physical memory
reservation. Disabling protection cancels queued recovery work; an unload
already dispatched cannot be undone. Settings preserve the selected thresholds
without applying them while protection is Off.

Automatic fitting targets an operating budget below the protection threshold.
Its extra workspace cushion is 2% of the relevant physical pool, bounded to
64–512 MiB and never more than one eighth of a small pool. Dedicated GPU fitting
also accounts for a measurable difference between the runtime heap size and
physical driver capacity. Protection still compares global usage on adapters
actually used by the provider, including other applications; its limit does not
become larger to accommodate an estimate.

CPU and Metal fitting respect both the available system RAM after its reserve
and the provider process budget. Each cold load refreshes the target for that
unloaded profile using current RAM headroom; native GPU fitting queries current
device free memory during loading. Catalog edits preserve unrelated active
presets byte for byte and share an exclusion with this refresh. Known host
allocations, including CPU spill from dedicated-GPU profiles, participate in RAM
admission. Missing native allocation reports remain unknown; they are never
invented or treated as proof that arbitrary co-residency fits. Native scheduling
continues to enforce model-count and dedicated-VRAM placement constraints.
Fitting is enabled when context, GPU layers, or both are Auto;
fully fixed allocations disable it. An explicit profile fitting Off also disables
it. Auto context uses a normal fit floor of 4096 tokens without expanding a model
whose declared context is smaller. Fixed context and layer counts remain fixed.
A model can still fail to load when its requested allocation cannot fit.

With Auto context and zero GPU layers, the main model is placed explicitly on
CPU so native fitting measures its host allocations. The saved device selection
and the draft's previous device placement are preserved.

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
Unknown GPU utilization and temperature stay unavailable. Power draw remains visible
as a dash when the driver cannot provide a reading; known zero readings remain valid.

Linux reads device power from hwmon `power1_average`, with `power1_input` as a
fallback, converting microwatts to watts. Configured caps and rated maximums
are not consumption readings. On an AMD APU the driver's power domain may cover
more than GPU cores alone; this is not an interchangeable whole-PC reading.
These driver measurements need no new administrator permissions.
macOS reads average GPU thermal sensors through the pinned read-only `macmon`
SMC adapter. Only GPU-family `Tg` float keys with finite, valid Celsius values
qualify; CPU or proximity sensors are not substituted. The sampler caches values
for two seconds and retries unavailable hardware after a cooldown. Adapter-wide
GPU active residency comes from macmon's IOReport GPU Stats counters, sampled on
a dedicated worker over a full two-second interval. Missing/invalid residency
states and stale samples remain unknown. Both temperature and activity work
without administrator permission. These are compatibility adapters to Apple's
sensor interfaces; unknown SMC keys or changed driver formats fail closed.
The same worker reads only identified GPU Energy counters with explicit mJ/uJ/nJ
units, divided by the measured sampling interval, to supply GPU power in watts.
This is a GPU energy-model estimate, not whole-system or board consumption.
Missing, reset, negative or unknown-unit counters stay unavailable. The optional
privileged powermetrics helper remains a fallback when standard telemetry cannot
supply a reading; its installation and lifetime are unchanged. Initial sampling
warmup does not offer administrator setup, and valid zero watts remains a reading.

Windows uses WDDM GPU Engine counters: per-process use is added for each physical
engine and the busiest engine supplies the adapter percentage, as in Task Manager.
It does not add parallel engines together. NVIDIA NVML and AMD ADL provide optional
power and temperature readings from the installed display driver. NVML reports
GPU/board power in milliwatts. AMD PMLog prefers a supported board-power sensor,
then ASIC power (both already watts); older Overdrive6 readings use eight
fractional bits. PMLog edge temperatures are already Celsius; Overdrive6 uses
millidegrees.
These are hardware readings, not a whole-PC power estimate. The app loads driver
DLLs from System32 or the installed NVIDIA NVSMI directory, never the working
directory or PATH, and uses the PCI address associated with each DXGI adapter.
Missing functions, unsupported sensors and failed queries stay unknown. No SDK,
extra monitoring app or administrator access is required for these Windows calls.
A [read-only Windows AMD diagnostic](../scripts/diagnostics/README.md) can report
which sensor APIs a local driver provides.

Windows Intel power and temperature use the driver's optional Intel Graphics
Control Library (`ControlLib.dll` from System32). Power is calculated from two
supported, explicitly typed energy/time snapshots, preferring total-card energy
then GPU-chip energy. Joules divided by seconds yields watts. Counter resets,
unsupported values, mismatched units and initial warmup stay unknown; reported
power limits and percentages are never converted into consumption.

AMD uses the bounded
read-only PMLog query at most every two seconds, with Overdrive6 as fallback.
Drivers exposing neither query leave power unknown. The current ADL SDK deprecates
the PMLog query in favor of a persistent shared-memory logging session; this
adapter deliberately does not create that extra driver session.
See [WDDM utilization](https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/),
[NVML sensors](https://docs.nvidia.com/deploy/nvml-api/latest/api/group__nvmlDeviceQueries.html)
and [ADL sensor units](https://gpuopen-librariesandsdks.github.io/adl/group__OVERDRIVE6API.html).

See [AMD sensor definitions](https://kernel.org/doc/html/latest/gpu/amdgpu/thermal.html#hwmon-interfaces).


### Telemetry coverage by platform

This is the implemented coverage. Drivers can still deny queries or omit a
sensor. Missing/unsupported data remains unknown rather than an assumed zero.

| Platform / driver | GPU utilization | GPU temperature | GPU power | VRAM / unified memory |
| --- | --- | --- | --- | --- |
| macOS Apple Silicon | Unprivileged IOReport active residency; optional helper fallback | Mean valid GPU thermal SMC float readings | Unprivileged IOReport GPU-energy counters; existing authorized helper fallback | Metal identifies unified memory; system RAM pool shown once |
| Windows WDDM | Busiest-engine WDDM/PDH reading | Optional NVML, AMD ADL or Intel IGCL | NVML, ADL PMLog/Overdrive6 or IGCL supported energy deltas | DXGI dedicated capacity, D3D12 UMA identity, global WDDM counters |
| Linux AMDGPU | Driver `gpu_busy_percent` | Device hwmon | Device hwmon average/input | AMD memory-kind query and global VRAM counters |
| Linux NVIDIA | Installed NVML utilization | NVML GPU temperature | NVML milliwatt consumption | NVML physical framebuffer capacity and allocations on supported x64 devices |
| Linux Intel | Installed Level Zero Sysman engine activity | Sysman GPU temperature sensors | Sysman card-power energy counter deltas | Verified device flags distinguish unified memory; local-memory module state supplies dedicated capacity |
| Other Linux drivers | Exported sysfs busy counters | Exported hwmon sensors | Exported hwmon sensors | Available DRM/sysfs topology and counters |

Linux vendor APIs are dynamically loaded from installed driver libraries. No
monitoring app, SDK or driver is downloaded/installed by these adapters. A GPU
can support Vulkan while omitting Sysman/NVML/IGCL telemetry. Root-only or absent
queries remain unavailable. Intel's card-power domain must be explicitly
available; package/CPU power, configured caps and board ratings are not used as
GPU consumption. Two valid counter samples are required before Intel power or
activity is reported.

NVIDIA data is matched by full PCI domain/bus/device/function. For protective
stops, NVML compute/graphics process queries must report a positive allocation
for a PID owned by the provider. A merely open GPU device, zero allocation,
unavailable-memory sentinel or denied process query cannot implicate an adapter.
The current release targets Linux x64; future NVIDIA unified-memory/NUMA hosts
need a separate topology contract before treating framebuffer data as dedicated.

macOS temperature/activity and Windows Radeon utilization/power/temperature
were exercised on physical devices. Intel and NVIDIA adapters have ABI,
conversion, ownership and cross-target checks; no Intel/NVIDIA hardware was
available for this audit. See [validation](VALIDATION.md).

Sources: [macmon sensor implementation](https://github.com/vladkens/macmon),
[Intel IGCL telemetry](https://intel.github.io/drivers.gpu.control-library/Control/api.html),
[Level Zero Sysman](https://oneapi-src.github.io/level-zero-spec/level-zero/latest/sysman/api.html),
[NVML](https://docs.nvidia.com/deploy/nvml-api/latest/api/group__nvmlDeviceQueries.html).

Numeric context, idle timeout and memory selectors include **Custom…**. The custom input stays inside the selector, with units and prefixes outside the input. Custom values obey the same numeric limits as presets; Auto, Provider default and Model limit retain their respective meanings. Categorical selections such as permissions, model identities and supported reasoning modes remain restricted to valid choices.
