# GPU and driver compatibility

hStudio uses a pinned llama.cpp runtime. Windows/Linux installers include the
CPU and Vulkan baseline; Apple Silicon macOS uses Metal and the system CPU
frameworks. Optional vendor backends are separate components managed by the app,
not a complete CUDA/HIP/SYCL payload in every installer. A module is usable only
when its driver, dependencies and hardware work together.

`npm start` acquires the same baseline as an installed app and compiles the Rust
core, without compiling llama.cpp or downloading every vendor backend. Rust and
Tauri's native desktop prerequisites remain necessary for source use. CMake,
shader compilers and GPU SDKs are required only for explicit engine compilation
with `--build`.

The Debian package declares the OpenMP and OpenSSL 3 libraries required by the
upstream core, so the package manager can install them with the app. AppImages
include their portable libraries. hStudio does not install graphics drivers.

## Optional acceleration

When an applicable acceleration component is missing, hStudio can offer setup
at launch and below **Default device** in **Settings → Provider defaults**.
**Ignore** closes the launch prompt. **Don't ask again** suppresses future launch
prompts; the setting remains available for deliberate setup later.

The app checks installed hardware, drivers and usable runtime libraries before
making an offer. Setup begins only after the user chooses it. The same component
shows download and verification progress, and completed components are retained
in hStudio's data rather than installed as a global SDK. Only the needed package
is obtained; matching, verified cached components can be reused. Verification uses
an isolated process and generated synthetic data, never the user's model files or
model settings. It does not replace or restart the running provider. A newly prepared
component is published only after its workload check succeeds and is used after
the provider next starts. An inconclusive check can be retried without replacing
the current component.

NVIDIA candidates require a driver-compatible CUDA variant and compatible GPU
compute capabilities. Windows Intel candidates require a usable Level Zero GPU.
AMD continues to prefer the existing Vulkan path; HIP is a conservative fallback
only when Vulkan cannot be used and the installed ROCm runtime, compiled GPU
target and loader dependencies have been verified. macOS Metal does not require
an additional vendor-backend download. Custom or non-modular engine builds do
not receive these managed-module offers.


## Drivers and hardware

Vulkan is an API, not a replacement display driver. The installed hardware,
operating system and driver must support the features required by the inference
backend. The pinned Vulkan backend requires a Vulkan 1.2 loader and suitable
compute capabilities; support for the Vulkan name alone is not a guarantee that
a particular model will run or fit in VRAM.

Examples where GPU acceleration may be unavailable:

- Windows is using its generic Microsoft Basic Display Adapter instead of the
  GPU manufacturer's driver.
- An older GPU has no suitable Vulkan implementation for that operating system.
  Intel lists HD Graphics 2500/4000 as having no Vulkan support on Windows.
- The driver is outdated, incomplete, disabled, or exposes insufficient features.
- A VM or remote session exposes a virtual adapter without suitable compute
  access. A physical GPU visible on the host does not imply access in the guest.

Modern vendor drivers commonly include Vulkan support. There is no single
universal Vulkan driver suitable for all hardware. hStudio does not replace
or silently install operating-system GPU drivers.

On Linux, the same compatibility requirement applies, but the components are
usually split between a kernel driver, a Vulkan userspace implementation and
its loader. Mesa RADV implements Vulkan for supported AMD GPUs; Mesa ANV does
so for supported Intel GPUs. NVIDIA has its own driver stack and Mesa also
maintains NVK for supported NVIDIA hardware. Having a working desktop or the
`libvulkan1` loader installed does not by itself prove that a compatible Vulkan
GPU device is available. Distribution packages and supported GPU generations
vary; use the OS/vendor's supported driver installation procedure.

## Availability and CPU fallback

The app first runs the selected runtime's device-list command. For the packaged
engine, it then checks GPU initialization and inference in an isolated process
with a generated, roughly 40 KiB single-layer GGUF. The check requests four input tokens
and two generated tokens, requires the selected device and full layer offload,
and validates finite output probabilities against expected results. It never
opens a user's model, exposes a profile or contacts an external provider.

Modules whose dependencies or driver cannot load are not usable GPU devices.
Concrete unsupported-kernel or incorrect-result failures exclude that device
from Auto and produce a warning. A successful enumeration with no eligible GPU
selects CPU inference; model/context RAM requirements still apply.
The packaged CPU implementations choose kernels appropriate to their supported
host. A CPU fallback does not create a Vulkan driver or provide GPU acceleration.

Insufficient free memory, a busy device and a timed-out synthetic workload are
inconclusive, rather than proof of incompatibility. These results do not disable
an installed device, force Auto to CPU or propose reinstalling an already present
component. A new acceleration component still needs a successful workload check
before publication. Free GPU resources and retry when such a check cannot finish.

An executable failure, malformed report or timed-out driver check is reported
as an error when enumeration itself cannot establish the available devices; it
is not reported as a successful CPU fallback. A damaged or incompatible core
runtime must still be repaired. Advanced executable overrides are not replaced
by an app binary or assumed to support the packaged engine's synthetic protocol.
The pinned Vulkan implementation excludes software CPU devices
by device type during normal enumeration; display-adapter names are insufficient
evidence of a usable inference backend.

Explicitly compiled static Vulkan runtimes retain their separately verified CPU
executable fallback. The ordinary prebuilt path uses the dynamic CPU core and
the Vulkan module in the packaged runtime. Optional acceleration components use
an app-managed runtime directory instead.

## Device and GPU-layer selection

Settings, model settings and auxiliary-model controls use the same selectors.
**GPU layers** defaults to Auto and offers All and a custom non-negative maximum. Zero keeps
model layers on the CPU, but the upstream runtime can still accelerate other
operations; choose **CPU only** in the device selector to disable device offload.
**Default device** offers Auto, CPU only and the IDs/names reported by the selected
runtime's `--list-devices` command. Auto identifies the resolved backend, such as
**Auto — CUDA**. Profiles retain their provider-default option;
draft device inheritance follows the primary model, while the draft's own
GPU-layer runtime default is Auto.

Detection runs off the UI thread, without opening a user model or starting the
exposed provider. It uses the same runtime selection, driver environment and CPU
fallback as inference, including the before-login owner's configuration.
Concurrent selectors share an in-flight request; reopening or returning to the
app can refresh the list automatically. While the provider has an active engine,
selector refreshes reuse its startup device report instead of running another
synthetic workload. Hot catalog changes also reuse that report.

Selecting a device stores its current CLI ID plus a separate persistent selection
identifier when one can be established. A backend-reported PCI address identifies
the physical adapter and correlates its representations across backends. The saved
choice also includes the backend: choosing CUDA does not silently change it to
Vulkan. Before starting or updating the catalog, hStudio resolves the saved
identifier into that engine's current ordinal. Missing or ambiguous matches remain
Unavailable and cannot silently select a different adapter at the old ordinal.

PCI addresses shared by multiple logical devices in the same backend are not
unique instance identities; no unavailable UUID is guessed. The sole built-in
Apple Silicon Metal GPU can instead use an OS-confirmed, exact-name logical key
when both inventories establish one unified-memory device. That key is not a
hardware UUID or PCI identity. Multiple Metal devices, duplicate names, dedicated
memory or missing OS confirmation do not qualify. Metal IORegistry IDs are not
assumed persistent across boots.

Choices without a supported persistent identifier retain their literal runtime
ID. Custom provider builds can expose additional backends and keep their own Auto
policy; hStudio does not apply a synthetic load protocol to an unknown engine.
Display-adapter telemetry remains separate from inference eligibility.

### Verification cache and lifetime

The owner process caches completed successful workload checks for five minutes
and other results for fifteen seconds. The key includes runtime/module file
identity, OS GPU inventory, device visibility variables and relevant startup
tweaks. Changing those inputs invalidates the cached result. The synthetic checks
have a combined deadline rather than multiplying an unbounded wait per device;
first-time driver enumeration retains its separate platform-aware startup budget.

Cancellation terminates the isolated child with a bounded wait. Successful checks
and ordinary cancellation remove its temporary GGUF; a wedged driver can delay
process or file release.
The pinned server's managed-instance protocol also exits on stdin EOF after
initialization, binding an initialized child to its owner on all platforms. Linux
additionally installs a parent-death signal before exec. On macOS and Windows,
owner death during native initialization can be noticed only after the upstream
stdin monitor starts; normal cancellation still kills the process. Crash cleanup
of temporary files is left to the OS temporary-directory lifecycle.

These checks do not change backend ranking, memory-protection thresholds or
on-request user-model loading. They establish that a small F32 workload runs;
they do not certify every kernel, quantization, speculative-decoding combination,
large allocation or backend's relative performance.

## Backend assessment — 4 November 2026

See [dynamic selection research](BACKEND_RESEARCH.md) for driver/architecture
gates, device-specific tweak scope and the limits of hosted Windows/Linux tests.

A device is hardware; Vulkan, CUDA, HIP, Metal and SYCL are implementations used
to access it. The same GPU can appear under multiple backends. Auto selects a
single backend group so it does not combine duplicate representations of a GPU.
A dropdown cannot enable an absent or unusable module. Auto is resolved when the inference runtime
starts; restart the provider after changing GPUs or drivers to refresh that
default. On hybrid machines, a confirmed discrete GPU takes priority over
integrated or unclassified adapters. Explicit device choices remain available.
Custom executable overrides retain that engine's own Auto policy, displayed
simply as Auto; enumeration still supplies its explicit device choices.

| Hardware | Auto policy | Baseline and optional choices |
| --- | --- | --- |
| Apple Silicon | Metal | Metal and CPU operations |
| NVIDIA on Windows/Linux | A prepared CUDA variant compatible with the driver and detected GPU generations; otherwise Vulkan, then CPU | CPU/Vulkan baseline; applicable isolated CUDA module prepared from the app |
| Supported AMD GPUs/APUs | Vulkan remains the conservative default for hStudio's previously tested Qwen/DFlash workload | CPU/Vulkan baseline; HIP fallback only after exact target and installed-runtime checks |
| Intel GPUs | Prepared usable SYCL on Windows; otherwise Vulkan, then CPU. Linux uses Vulkan | CPU/Vulkan baseline; Windows SYCL component only when its GPU runtime is usable |
| No usable accelerator | CPU | CPU; an OS-advertised NPU is not automatically a llama.cpp device |

This is an availability-based recommendation, not a benchmark ranking. CUDA
variants are gated conservatively against the installed driver and the whole
detected GPU group. CUDA 13 excludes pre-Turing Maxwell, Pascal and Volta; CUDA
12 packages have their own generation and driver limits. Older or unsupported
NVIDIA devices can still use Vulkan if its own requirements are met. HIP/ROCm
requires a compatible compiled target and dependencies; an AMD marketing name
alone does not establish support. No Windows/Linux GPU performance comparison
was run for this change.

To compare another backend, use the same model/quantization,
context, GPU placement and memory settings on the same host. Measure prompt
processing and generation separately, first-token latency, peak memory and
stability. Also check Flash Attention, KV-cache formats and draft/DFlash support.
`llama-bench` distinguishes prompt processing (`pp`), generation (`tg`) and combined
workloads (`pg`). A single token/s number or the GPU vendor name cannot establish
the best backend for every workload.

**Vulkan memory workaround** defaults to **Auto**. The patched runtime checks
the memory heaps exposed by each Vulkan device and avoids the problematic
host-visible VRAM path when the full device heap is not CPU-visible. It does
not infer this from the GPU vendor. **On** forces the workaround; **Off** really
bypasses the automatic workaround and uses the ordinary host-visible preference.
UMA devices retain their separate allocation path. Off requires a verified
runtime with the `auto-on-off-v1` feature; an unsupported custom engine cannot
silently accept Off. A small **Auto recommended** tag accompanies manual modes.

Windows/Linux release builds include the native patch and verify its feature
receipt. Source launches without an SDK can acquire a separately published
module; until that module is published, forced Off is unavailable with the
unpatched upstream package. See [runtime policy](RUNTIME_POLICY.md) for exact
engine and patch versions, distribution and test boundaries.

Optional larger CUDA launch queues remain manual and target multi-GPU
prompt-processing stalls. Hardware availability alone is not evidence of a
performance gain. Both preferences are captured at provider startup and inherited
by later workers, so changing them requires stopping the engine. Ordinary
device/profile changes keep their existing catalog-update behavior.

Primary references for the assessment:

- [Pinned llama.cpp build options and combined backends](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/docs/build.md)
- [NVIDIA CUDA driver compatibility](https://docs.nvidia.com/deploy/cuda-compatibility/minor-version-compatibility.html)
- [Pinned llama.cpp SYCL support](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/docs/backend/SYCL.md)
- [AMD's llama.cpp/ROCm deployment guide](https://rocm.docs.amd.com/projects/ai-ecosystem/en/latest/inference/llamacpp.html)
- [Khronos platform support, including macOS portability](https://docs.vulkan.org/guide/latest/platforms.html)
- [NVIDIA Vulkan driver support](https://developer.nvidia.com/vulkan-driver)
- [Pinned llama-bench methodology](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/tools/llama-bench/README.md)

## Driver and fallback sources

- [Vulkan loader and installable drivers](https://docs.vulkan.org/guide/latest/loader.html)
- [Microsoft Basic Display Adapter](https://support.microsoft.com/en-us/windows/hardware/display-graphics/microsoft-basic-display-adapter-in-windows)
- [Intel supported graphics APIs](https://www.intel.com/content/www/us/en/support/articles/000005524/graphics.html)
- [Mesa platforms and drivers](https://docs.mesa3d.org/systems.html)
- [Mesa RADV](https://docs.mesa3d.org/drivers/radv.html)
- [Pinned Vulkan initialization and device filtering](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/ggml/src/ggml-vulkan/ggml-vulkan.cpp)
- [Pinned GGML device identity contract](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/ggml/include/ggml-backend.h#L163)
- [Pinned engine device identity records](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/src/llama.cpp#L302)
- [Pinned managed-instance EOF handling](https://github.com/ggml-org/llama.cpp/blob/240d68fcfe0c2a1f298c8e18ca181368b1914259/tools/server/server-common.cpp#L2241)

## Resource attribution

Home’s Overview separates hStudio's GPU usage from the adapter total only when the driver
provides usable process accounting. Its scope is the provider/desktop owner and
their model/helper children; overlapping process roots are counted once.

On Linux, DRM `fdinfo` clients are deduplicated by PCI device and client ID,
including inherited or duplicated descriptors. Engine-time deltas are
normalized by elapsed time and any reported engine capacity, then combined by
the busiest engine rather than adding parallel engines. The first sample, an
unreadable live process, invalid counters or unsupported drivers remain unknown.
For dedicated VRAM, resident allocation bytes are used rather than requested
allocation size. Shared buffer charges can overlap between DRM clients, so the
hStudio segment is a conservative lower bound of private resident bytes;
shared buffers remain in the System segment. The legend tooltip explains this.
This does not change the adapter-wide measurements used for protection.

On Windows, existing WDDM GPU Engine counters provide per-process utilization
on the same busiest engine selected by the adapter total, so another engine's
activity is not subtracted from it. Linux engine deltas are recent activity
estimates; the driver's adapter-wide busy counter can cover a different sample
interval. This distinction is stated in the legend tooltip. WDDM's GPU
Process Memory counter can charge the same shared allocation to several
processes, so summing it is not presented as a physical VRAM split. On macOS,
cross-process Metal GPU attribution is unavailable from the current reader;
physical footprint is already attributed in the unified-memory bar. Neither OS
substitutes a caller-local allocation count for a system-wide measurement.
Missing attribution keeps the Total legend. Independently sampled app and
overall counters that disagree also keep Total until they form a valid split.

Accounting contracts: [Linux DRM usage statistics](https://docs.kernel.org/gpu/drm-usage-stats.html)
and [Microsoft GPU performance counters](https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/).

## Validation scope

The isolated synthetic workload passed on Metal and Vulkan. The Linux engine
reported a PCI address for the tested Vulkan device. Both hosts also passed an initialized
server's exit-on-stdin-EOF check. Tests cover ordinal changes, missing devices,
unambiguous PCI correlation, Apple built-in logical-key requirements, temporary
pressure versus incompatibility, numerical validation, cancellation/reaping and
temporary-file cleanup. No physical CUDA, HIP, SYCL or Windows GPU workload was
executed for this addition.

The host macOS checks built an isolated CPU-only binary from the pinned source,
verified its system-only library dependencies, and generated 12 tokens through
its HTTP API. A separate app-core test simulated a missing Vulkan loader and
verified actual CPU inference, the selected runtime path and the Activity
warning. Device-report tests cover a working GPU, no devices, malformed reports
and unrelated failures; Windows status-code cases cover missing DLLs and illegal
instructions. The Windows-specific selection module and its tests were
cross-typechecked, not executed on Windows hardware.

The subsequent prebuilt-runtime change adds a manual
[Windows/Linux compatibility workflow](../.github/workflows/runtime-compatibility.yml).
It verifies the CPU/Vulkan baseline without an inference SDK or native app build,
checks PE/ELF dependencies and exercises CPU inference through the router. The
router protocol fixture also passed locally on macOS with the pinned engine.
Executed checks are recorded in [validation](VALIDATION.md). A configured
workflow alone is not execution evidence. These checks do not replace clean-OS
installer validation or establish CUDA/HIP/SYCL performance on physical GPUs.

The download/library audit retained the shared pause/resume journal and safe
no-overwrite promotion. Download directories currently require hard links
(NTFS/APFS/ext4 or equivalent); exFAT/FAT is rejected before starting a transfer.
Existing models on such volumes can still be scanned. Catalog filenames are
validated against portable Windows naming rules without silently renaming
remote files; local file imports retain their OS-native filenames. Split GGUF
handling preserves original extension/marker case and Unicode path prefixes.
See [Microsoft filename rules](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file).
