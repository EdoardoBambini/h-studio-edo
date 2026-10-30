# GPU and driver compatibility

Llama Deck's Windows/Linux packages include a Vulkan runtime and an independent
CPU runtime. macOS 13.3+ on Apple Silicon uses the system Metal and Accelerate frameworks.
The Vulkan SDK, shader compiler, CMake and other development tools are only
build prerequisites; an installed app does not need them.

## Drivers and hardware

Vulkan is an API, not a replacement display driver. The installed hardware,
operating system and driver must support the features required by the inference
backend. The pinned llama.cpp backend requires a Vulkan 1.2 loader and suitable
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
universal Vulkan driver suitable for all hardware. Llama Deck does not replace
or silently install operating-system GPU drivers.

On Linux, the same compatibility requirement applies, but the components are
usually split between a kernel driver, a Vulkan userspace implementation and
its loader. Mesa RADV implements Vulkan for supported AMD GPUs; Mesa ANV does
so for supported Intel GPUs. NVIDIA has its own driver stack and Mesa also
maintains NVK for supported NVIDIA hardware. Having a working desktop or the
`libvulkan1` loader installed does not by itself prove that a compatible Vulkan
GPU device is available. Distribution packages and supported GPU generations
vary; use the OS/vendor's supported driver installation procedure.

## CPU fallback

Before starting a bundled Vulkan provider, the app runs its device-list command.
No model is opened by this check. A valid empty device report, a missing GPU
runtime library, or unsupported optimized CPU instructions selects the separate
CPU executable. The CPU executable is checked before provider startup. The app
records the reason in Activity and reports the actual executable in its runtime
path. Inference can be much slower and model/context RAM requirements still
apply.

An unrelated executable failure, malformed report or timed-out driver check is
reported as an error instead of being disguised as a successful fallback.
Advanced executable overrides are used as configured and are not replaced.
The pinned Vulkan implementation excludes software CPU devices by their Vulkan
device type during normal enumeration; Llama Deck does not guess compatibility
from a GPU's marketing name.

The x64 fallback is built without AVX/AVX2/FMA/F16C/BMI2/SSE4.2 requirements.
The normal GPU runtime retains its optimized CPU kernels. Fallback does not
provide CUDA, ROCm, DirectML or a synthetic Vulkan driver.

## Sources

- [Vulkan loader and installable drivers](https://docs.vulkan.org/guide/latest/loader.html)
- [Microsoft Basic Display Adapter](https://support.microsoft.com/en-us/windows/hardware/display-graphics/microsoft-basic-display-adapter-in-windows)
- [Intel supported graphics APIs](https://www.intel.com/content/www/us/en/support/articles/000005524/graphics.html)
- [Mesa platforms and drivers](https://docs.mesa3d.org/systems.html)
- [Mesa RADV](https://docs.mesa3d.org/drivers/radv.html)
- [Pinned Vulkan initialization and device filtering](https://github.com/ggml-org/llama.cpp/blob/d854d98bae598388ecea1ed84396587e5edc326d/ggml/src/ggml-vulkan/ggml-vulkan.cpp)

## Validation scope

The host macOS checks built an isolated CPU-only binary from the pinned source,
verified its system-only library dependencies, and generated 12 tokens through
its HTTP API. A separate app-core test simulated a missing Vulkan loader and
verified actual CPU inference, the selected runtime path and the Activity
warning. Device-report tests cover a working GPU, no devices, malformed reports
and unrelated failures; Windows status-code cases cover missing DLLs and illegal
instructions. The Windows-specific selection module and its tests were
cross-typechecked, not executed on Windows hardware.

`npm run test:runtime` also invokes the independent CPU smoke test for packaged
Vulkan runtimes on native Windows/Linux CI. This configured check does not
replace clean-OS installer validation or prove support for every GPU/driver.

The download/library audit retained the shared pause/resume journal and safe
no-overwrite promotion. Download directories currently require hard links
(NTFS/APFS/ext4 or equivalent); exFAT/FAT is rejected before starting a transfer.
Existing models on such volumes can still be scanned. Catalog filenames are
validated against portable Windows naming rules without silently renaming
remote files; local file imports retain their OS-native filenames. Split GGUF
handling preserves original extension/marker case and Unicode path prefixes.
See [Microsoft filename rules](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file).
