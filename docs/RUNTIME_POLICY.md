# Provider runtime and Vulkan policy

The engine base is llama.cpp **b12167**, commit
`240d68fcfe0c2a1f298c8e18ca181368b1914259`, with runtime recipe **4**.
CPU, Metal and optional CUDA/HIP/SYCL packages are integrity-pinned upstream
archives. CUDA 13 remains the existing 13.4 variant; this update does not silently
raise its driver requirements or replace its licence with a different version.

## Native Vulkan allocation

The Windows/Linux baseline replaces only its Vulkan backend module, built
against the same exact engine revision. The patch backports upstream
[ReBAR detection](https://github.com/ggml-org/llama.cpp/pull/31658), commit
`80088fa60b439dd285206b9b665465a8337c59b6`, and adds explicit allocation overrides:

- **Auto** checks each Vulkan device's exposed memory types/heaps. A small,
  separate host-visible BAR does not become a preferred model-allocation pool.
- **On** forces the device-local allocation path.
- **Off** really restores the host-visible-first preference, even when the
  native ReBAR check would otherwise apply the workaround.

This is a per-device runtime decision, not an AMD/NVIDIA model-name heuristic.
UMA devices keep their separate allocation path. CUDA launch-queue tuning stays
manual and independent.

The native extension reads `HSTUDIO_VULKAN_MEMORY_WORKAROUND=auto|on|off`.
hStudio removes inherited values before applying its saved preference. On also
sets the legacy force-On variable for compatible custom engines; Off takes
precedence over a legacy force-On value in the patched backend. Setting the
legacy variable to `0` would not disable it because upstream checks its presence.

A runtime manifest advertises `features.vulkanMemoryPolicy=auto-on-off-v1` only
when the patched native module is installed. Its receipt records engine commit,
recipe, OS/architecture, module name, size, SHA-256 and the upstream backport.
Installation checks these fields, verifies the module, preserves the existing
core, and publishes the complete resource directory atomically. Startup verifies
the advertised native file's hash and capability marker before allowing a
forced Off selection that can use Vulkan. Unsupported custom/unpatched engines
receive a setup error instead of silently treating Off as Auto.

Optional CUDA/HIP/SYCL installation copies the verified baseline and preserves
its patched Vulkan file and feature receipt. It must not replace this file with
an unpatched module or reuse a generation from another engine/recipe.

## Source launch and packaging

`npm start` does not install a GPU SDK or request administrator access. If the
Vulkan build prerequisites are already available, preparation builds only the
patched Vulkan module. Otherwise it can download the exact engine-specific
module from the project's separate immutable runtime release, verifying both
the release-asset digest and the internal module receipt.

Before that component release exists, a source checkout without a Vulkan SDK
can still acquire and use the ordinary upstream runtime. It does **not** claim
that this unpatched runtime supports forced Off or the backported ReBAR behavior.
Use the published module or compile the module locally to enable those features.
Packages built from this source include it; end users need only their GPU
driver, not build tools.

Explicit native module build and installation:

```sh
node scripts/build-vulkan-policy.mjs --build --install
```

A full manual `npm run runtime:prepare -- --build --backend=vulkan` applies the
same patch to the pinned source and includes the independent CPU fallback.
Generated source stays in `.runtime-build/policy-source-<commit>`; unrelated
edits to that cache are rejected rather than silently entering a pinned build.

All Windows/Linux app-package builds require the verified patched module.
The release workflow first runs source checks, builds the two native modules
with fail-fast matrix cancellation, and publishes their immutable component
release only during an actual app release. Desktop builders reuse those
artifacts instead of recompiling them. Build-only and manual module-validation
runs do not publish releases by default. On later app builds, the native jobs
first check for the same published engine/recipe/policy components, before
installing any Vulkan SDK. They verify archive and internal module receipts and
reuse the original archive bytes. Rebuilding or repacking is not assumed to
produce identical binaries or gzip archives. Missing releases and pending drafts
use the native build path; malformed or incomplete published releases fail.
CI can read a private component release using its repository token; ordinary
source downloads remain anonymous. The CI token is sent only to GitHub API
requests, including the initial binary-asset request, never redirect hosts.
Publication uploads into a draft,
verifies both exact native archive names, sizes and SHA-256 digests, then makes
the release available. An interrupted upload remains a draft and can be retried;
an already published release is reused only when both archives still match.
Runtime component releases are marked
`latest=false` so they do not become app-update offers.

The module workflow can be run separately as **Build Vulkan runtime modules**.
The component release uses `runtime-<engine tag>-r<recipe>-policy-v1`, for example
`runtime-b12167-r4-policy-v1`; changing the policy
contract requires a new policy version rather than overwriting old artifacts.
A fork can use `H_STUDIO_RUNTIME_REPOSITORY=owner/repo` for its public source
module downloads. No app/update credential is forwarded to module redirects.

## Verification boundaries

The isolated Linux Vulkan test generated eight tokens in each of Auto, On
and Off, with all 31 layers offloaded. Auto detected the affected allocation
layout and applied the workaround. Off selected the ordinary path even while
the legacy force-On environment variable was deliberately set. The test did not
change the installed app, services, model files or firmware settings.

macOS used the updated upstream Metal/CPU package. The Windows module build
and installer setup were checked structurally; this does not constitute a new
Windows GPU execution test. A synthetic workload or heap classification does
not guarantee every driver/model combination is faster. Manual overrides remain
available for driver exceptions, and memory protection remains independent.
