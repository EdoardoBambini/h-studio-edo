# Backend selection research

Reviewed 4 November 2026 against hStudio's pinned llama.cpp revision
`d854d98bae598388ecea1ed84396587e5edc326d` (`b11889`) and vendor documentation.
This records selection constraints and tuning rationale, not new performance
measurements on Windows/Linux hardware.

## A usable backend comes before a ranking

GPU vendor, an installed SDK and a backend DLL are different evidence. A
candidate must have a matching OS/architecture package, required user-space
libraries, a compatible driver and a device the actual inference runtime can
enumerate. A backend that enumerates successfully can still fail on a particular
model operation or unsupported compiled GPU target. Preserve the error rather
than reporting a measured speed advantage or a successful model test.

| Hardware | Candidate order and eligibility |
| --- | --- |
| Apple Silicon | Metal, then CPU if unavailable. Metal is the native upstream path; using Vulkan adds a portability implementation. |
| NVIDIA | Compatible CUDA package, then Vulkan, then CPU. Check driver/runtime and GPU-generation coverage; do not choose the newest CUDA solely from the vendor name. |
| AMD discrete GPU | Keep Vulkan as the conservative Auto choice for hStudio's currently verified workload. Offer HIP when the package includes the exact GPU target and its driver/runtime combination is supported; promote it only after relevant workload validation. Neither is a proven universal winner. |
| AMD APU | Use a backend that supports the detected shared-memory device and packaged target. Do not apply discrete-VRAM workarounds or infer compatibility from an RDNA marketing generation. |
| Intel GPU | SYCL is a candidate when matching Intel runtime dependencies and driver are available; otherwise Vulkan, then CPU. Older Intel GPUs have different compute support. |
| Mixed or multiple GPUs | Select within a usable backend, avoid counting one physical GPU twice under different backends, and retain explicit device choices. More devices can increase capacity without improving single-request latency. |

The displayed Auto value should identify the resolved backend. "Recommended"
is an honest deterministic policy description; "fastest" requires a benchmark
of the actual model, quantization, context and workload. Preserve an explicit
selection if unavailable and report the limitation instead of substituting an
unrelated device silently.

## Distribution and explicit setup

The baseline is CPU/Vulkan on Windows/Linux and Metal on Apple Silicon. Both
source startup and release preparation use that baseline. Dynamic loading is a
module mechanism, not a reason to ship every vendor library in the installer.
Optional components use the engine revision and asset hashes already fixed by
the app; arbitrary unrelated backend DLLs are not treated as compatible.

Offers are based on proven available hardware and driver/runtime combinations.
They appear at launch and under Provider defaults, with explicit setup, progress,
Ignore and Don't ask again. Suppressing launch offers does not hide manual setup.
An offer alone neither starts a download nor loads a model. Prepared components
are retained privately; active inference is not restarted automatically.

CUDA uses the driver and whole-GPU compute-capability checks below. Windows SYCL
requires a usable Level Zero GPU. HIP is considered only as a fallback when
Vulkan is unavailable, with installed ROCm and compiled-target/dependency proof.
A working AMD Vulkan path already matches the conservative selection policy and
therefore is not advertised as needing another module.


## Vendor and runtime constraints

NVIDIA's [compatibility table](https://docs.nvidia.com/deploy/cuda-compatibility/minor-version-compatibility.html)
places CUDA 12 and CUDA 13 in different minimum-driver ranges and documents
limitations for PTX/features under minor compatibility. CUDA 13 also removes
offline/library support for pre-Turing Maxwell, Pascal and Volta. The pinned
[CUDA CMake recipe](https://github.com/ggml-org/llama.cpp/blob/d854d98bae598388ecea1ed84396587e5edc326d/ggml/src/ggml-cuda/CMakeLists.txt)
includes those older targets only with a pre-13 toolkit. Packaging CUDA 13 alone
therefore does not cover every NVIDIA GPU. See the [CUDA 13 release notes](https://docs.nvidia.com/cuda/archive/13.0.0/cuda-toolkit-release-notes/).

AMD publishes a [llama.cpp deployment guide](https://rocm.docs.amd.com/projects/ai-ecosystem/en/latest/inference/llamacpp.html)
and a [target/platform support matrix](https://github.com/ROCm/TheRock/blob/main/SUPPORTED_GPUS.md).
Supported runtime libraries and the graphics driver remain separate. An RDNA
family name does not establish that the package contains its code objects or
rocBLAS kernels. A matching target such as `gfx1100` makes HIP a candidate.
Benchmark it against Vulkan for the intended workload. Do not automatically
apply `HSA_OVERRIDE_GFX_VERSION` to unsupported hardware.

The pinned [SYCL guide](https://github.com/ggml-org/llama.cpp/blob/d854d98bae598388ecea1ed84396587e5edc326d/docs/backend/SYCL.md)
targets Intel GPUs. Its Ubuntu packages require matching oneAPI components and
drivers already present. Downloading that binary does not itself provide a
self-contained runtime. Compiler/SDK presence is not a substitute for loading
the required runtime libraries. Generic wiki feature tables can lag the pinned
implementation; this guide already documents Flash Attention and Intel-specific
memory paths absent or uncertain in older tables.

## Relevant tweaks

Expose a tweak only for the backend/device where it has an effect. Keep it
disabled unless it is a justified default or the user opts into troubleshooting.

| Setting | Applicable case | Default and rationale |
| --- | --- | --- |
| AMD Vulkan host-visible VRAM workaround | Configuration using an AMD **discrete** GPU through Vulkan; useful when small host-visible BAR placement causes slow transfers/shared-memory accounting. | Off without evidence of the issue. Vulkan's flag is process-wide, not a per-vendor device mask; other discrete Vulkan workers in that process use the same allocation policy. Other backends ignore it, and Vulkan's UMA path bypasses it. |
| CUDA launch-queue expansion | CUDA multi-GPU pipeline workloads. | Optional; upstream documents `CUDA_SCALE_LAUNCH_QUEUES=4x` for reducing CPU-side prompt-processing stalls. No claimed benefit on every single GPU. |
| SYCL stable multi-GPU transfer | Intel SYCL multi-GPU, particularly mixed integrated/discrete devices or transfer instability. | A documented troubleshooting candidate, not a new default or unconditional UI control. The current source defaults to mode 0 and forces it when Level Zero allocation support is disabled. Mode 2 is useful only with the required build/runtime capability and has a speed cost. |
| Flash Attention | Model/backend combination with compatible attention operations. | Keep engine Auto generally; the documented DFlash recipe uses On, which hStudio already supplies by default for those profiles. |
| Memory fitting and GPU layers | All usable GPU backends. | Keep memory fitting and explicit resource protections. Custom layer limits remain a deliberate capacity/performance tradeoff. |

The AMD flag is a memory-allocation policy, not a general "make AMD faster"
switch. The pinned [allocation code](https://github.com/ggml-org/llama.cpp/blob/d854d98bae598388ecea1ed84396587e5edc326d/ggml/src/ggml-vulkan/ggml-vulkan-buffers.cpp)
handles UMA before the disable-host-visible branch, so that flag has no effect
on that UMA path. The runtime enables it by **environment-variable presence**;
writing `0` does not disable it. Remove an app-owned variable when inactive.
Upstream reports [#27097](https://github.com/ggml-org/llama.cpp/issues/27097) and
[#30888](https://github.com/ggml-org/llama.cpp/issues/30888) describe specific
driver/BAR failures, not a blanket guarantee for every AMD card. Some reports
in the thread concern Intel, reinforcing that memory-layout evidence is more
specific than a vendor name.

The CUDA queue option is specified by NVIDIA's
[runtime environment reference](https://docs.nvidia.com/cuda/cuda-programming-guide/05-appendices/environment-variables.html#cuda-scale-launch-queues)
and recommended for multi-GPU pipeline prompt workloads by the pinned
[llama.cpp build guide](https://github.com/ggml-org/llama.cpp/blob/d854d98bae598388ecea1ed84396587e5edc326d/docs/build.md#cuda_scale_launch_queues).
The app's `parallel=1` controls inference slots, not GPU layer splitting; its
unchanged upstream layer split default can still use several CUDA GPUs. Count
usable CUDA devices enumerated by the inference runtime, not duplicate adapters
seen in telemetry. Setting the queue flag does not itself enable a missing
backend or unsupported GPU. Its potential benefit concerns selected multi-GPU
work; using the same valid setting on a subsequent single-GPU request is not a
claim of a single-GPU speed improvement.

These environment options are captured when the router starts and inherited by
its model workers. Gate them against usable hardware at that point and keep the
user's opt-in for later profile changes. Basing the inherited flag only on the
profiles enabled at startup would silently omit it for a newly added profile.
The UI can still show a tweak only when the configuration has a useful target.
Changing either process-wide option requires restarting the provider; changing
an ordinary profile's device should retain the existing hot-update path.

Do not auto-enable peer-to-peer access: the pinned
[multi-GPU guide](https://github.com/ggml-org/llama.cpp/blob/d854d98bae598388ecea1ed84396587e5edc326d/docs/multi-gpu.md)
warns about crashes or corrupt output on some systems. Keep its compatible layer
split default rather than silently selecting experimental tensor splitting.
Likewise, do not enable system-memory oversubscription as a speed optimization:
it can create PCIe paging and desktop stalls. Forced MMQ/cuBLAS choices are
build/precision/memory tradeoffs, not universal runtime speed switches.

## Model and workload checks

The pinned [DFlash instructions](https://github.com/ggml-org/llama.cpp/blob/d854d98bae598388ecea1ed84396587e5edc326d/docs/speculative.md)
require a helper trained for the target and show Flash Attention enabled. A
backend change needs a real target/helper test, not only device enumeration.
Quantized KV formats, attention kernels and experimental multi-GPU modes can
also impose constraints. Keep existing model-specific profile settings rather
than assuming backend eligibility proves all operations are supported.

For a performance decision, use the same GGUF, cache precision, context, GPU
placement and memory reserve. Compare prompt processing, first-token latency,
generation, peak memory and correctness. The upstream
[benchmark tool](https://github.com/ggml-org/llama.cpp/blob/d854d98bae598388ecea1ed84396587e5edc326d/tools/llama-bench/README.md)
separates those workloads; a single public tokens/s figure is insufficient.

## Useful Windows/Linux CI without local GPUs

[Standard hosted runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
are useful for package extraction, architecture/version checks, DLL/shared-library
dependencies, no-GPU enumeration, fallback handling, tiny-model CPU inference,
router lifecycle and source startup without an installed GPU SDK. They do not
establish discrete GPU kernel correctness, target/helper speed or real GPU memory
telemetry. GPU-enabled larger runners are a different paid resource.

An economical manual workflow can put Node/source checks first, then use two
fail-fast Windows/Linux jobs for pinned-package verification and CPU smoke tests.
It should reuse verified caches and stop before full packaging/release work.
Physical/self-hosted GPU checks remain necessary for CUDA/HIP/SYCL performance
or claims about which backend is best on a particular card.

The manual-only [`Check prebuilt runtimes`](../.github/workflows/runtime-compatibility.yml)
workflow implements this smaller check. It fixes the checked source commit before
starting the two native jobs, verifies only CPU/Vulkan baseline assets, inspects
PE/ELF dependencies, enumerates devices and exercises lazy router loading, CPU
inference and context metadata. It installs no inference SDK and builds no Rust
or desktop bundle. The pinned model is 105,454,144 bytes; CUDA/HIP/SYCL packages
are deliberately excluded from these CPU-hosted jobs. This checks the upstream
runtime packaging contract, not hStudio's complete native integration.

Large all-vendor installer probes and their NSIS compression override were
removed when distribution returned to the baseline. Developer-only
`--all-backends` acquisition remains an explicit diagnostic tool; it is never
selected implicitly by CI, source launch or release preparation.

For AppImage packaging, Tauri's linuxdeploy revision `07333c6` accepts the
semicolon-separated `LINUXDEPLOY_EXCLUDED_LIBRARIES` environment variable. Its
[dependency tracer](https://github.com/linuxdeploy/linuxdeploy/blob/07333c6/src/core/elf_file.cpp#L215-L225)
can tolerate an unavailable optional driver/runtime SONAME if it matches that
list. Excluding a module's own filename does not bypass dependency tracing for
an already staged module. The baseline payload contains Vulkan and CPU modules; allow only known
external GPU dependency names. A missing required core dependency remains an
error. This packaging exception does not make that backend usable on a host
without its required runtime and driver.
