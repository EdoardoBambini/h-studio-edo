# Building and releasing

Release installers include the hStudio interface, Rust core and pinned llama.cpp runtime. Apple Silicon installers also include the optional Tailscale system CLI/daemon used for access before login. Users install the app and add a model; they do not compile or separately install llama.cpp, Go or Homebrew. GGUF model files are not bundled.

Generated binaries, runtime build directories, downloaded dependencies and release installers are ignored by git. Source, lockfiles, build scripts and license notices belong in the repository. Distribute binaries as GitHub Release assets, not source commits.

## Build prerequisites

Use Node.js 22 LTS, npm, a current Rust stable toolchain (at least 1.90), Git, CMake and a C++ compiler. The lockfiles capture package versions; the host SDK and compiler also affect the result.

| Platform | Native requirements | Bundled inference backend |
|---|---|---|
| Linux x64 | GCC/Clang, WebKitGTK 4.1, GTK/AppIndicator dependencies, Vulkan development headers and `glslc` | Vulkan + CPU |
| Windows x64 | Visual Studio C++ build tools, Windows SDK, WebView2, Vulkan SDK | Vulkan + CPU |
| macOS arm64 (Apple Silicon, 13.3+) | Xcode command line tools and macOS SDK | Metal + CPU |

The Vulkan SDK is a build dependency; it is not a substitute for an installed GPU driver on the user's machine. A CPU path does not imply that every model fits in available system memory. CUDA and ROCm builds are not part of this initial matrix. See [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) and [llama.cpp build instructions](https://github.com/ggml-org/llama.cpp/blob/master/docs/build.md).

Windows/Linux Vulkan packages also include a separate CPU executable, so a missing Vulkan runtime library does not prevent CPU inference. Device probing selects it when appropriate and records the reason in Activity. See [GPU compatibility](GPU_COMPATIBILITY.md). Native smoke checks exercise this executable separately.

Apple Silicon packages require macOS 13.3 or newer. The pinned inference runtime uses the modern Accelerate LAPACK/BLAS interface introduced in 13.3; the app and its bundled executable use the same minimum OS version.

On Ubuntu 24.04:

```sh
sudo apt-get update
sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential libssl-dev \
  libxdo-dev libayatana-appindicator3-dev librsvg2-dev patchelf cmake \
  ninja-build libvulkan-dev glslc spirv-headers
```

Linux release builds produce a Debian package and an optional AppImage. The Debian package keeps the provider executable and resources at persistent paths required by its before-login service. Temporary AppImage mounts are not a supported first-install service path; ordinary desktop inference works in the AppImage. The packages are built on Ubuntu 24.04; compatibility with older distributions is not guaranteed.

On Windows, use a Visual Studio developer terminal with the C++ workload and CMake available. The workflows install the official LunarG Vulkan SDK **1.4.357.0**, validate the installer's Authenticode signature, and add its `Bin` directory to `PATH`. They follow the unattended installation interface in the [LunarG Windows guide](https://vulkan.lunarg.com/doc/view/1.4.313.0/windows/getting_started.html). The current upstream [llama.cpp Vulkan workflow](https://github.com/ggml-org/llama.cpp/blob/master/.github/workflows/build-vulkan.yml) uses the same SDK version.

## Local build

From the repository root:

```sh
npm ci
npm run check
npm test
npm run runtime:prepare
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
npm run test:runtime
npm run tauri -- build
```

`runtime:prepare` compiles the pinned llama.cpp commit and stages its runtime resources under `src-tauri/resources/runtimes`. It requires Internet access the first time to obtain source, unless the required source has already been archived. This is a build-time operation. The installed release runs its packaged runtime locally.

On macOS, `runtime:prepare` also builds the system Tailscale component from the source revision in `tailscale.runtime.lock.json` (currently Tailscale **v1.104.4**, commit `27047635f237d1f3e0b08c0f487674757f30d2f7`). The recipe uses pinned **Go 1.27.3**, downloading its checksum-verified Apple Silicon archive into `.runtime-build/tailscale` when needed. It never installs Go globally. `npm start` performs the same preparation when resources are missing. The CLI, daemon, manifest and license notices are staged under `src-tauri/resources/tailscale` and remain ignored by git. `runtime:verify` checks the pinned revision, inventory and file hashes. The native app compiles in the manifest digest and checks the bundled files again before privileged setup; packaging checks verify those resources after bundling.

The installed app can configure its Tailscale launch daemon only after an explicit user confirmation and administrator authorization, followed by browser authentication. Building or merely launching the app does not install that daemon. Failed setup restores the previous runtime/state and GUI connection; the existing GUI profile is retained. Initial system sign-in may create a new tailnet node/IP, while later boots reuse the saved profile.

The native bundles appear under `src-tauri/target/release/bundle/`. Keep the entire bundle or use its installer; a lone GUI executable is not a complete installation. The application must be able to locate its resources after moving the installed app.

For frontend-only development, `npm run dev` provides the interface. Native filesystem, process and OS operations require the Tauri desktop runtime; a browser preview does not exercise those features.

## GitHub workflows

The CI and Build release entrypoints are **manual only**. Pushes, pull requests and tags do not start builds automatically. Both entrypoints reuse the same staged workflows:

1. **Release preflight** (release only): check the existing tag and commit, verify all five package/lockfile version entries, and validate updater configuration and perform a real signature with its protected key/password, checking the resulting key ID against the public key. A setup error stops here before native runners start.
2. **Source checks and frontend**: one Ubuntu job runs TypeScript, frontend/unit tests, build-script tests and the frontend build. The checked desktop and remote-chat assets are reused on every platform instead of rebuilt and retested three times.
3. **Windows startup permissions** run alongside the source gate, using both Windows PowerShell 5.1 (the app’s host) and PowerShell 7. Both gates must pass before a fail-fast Linux/Windows/macOS matrix checks the remaining OS service helpers, runs Rust tests and verifies pinned download resume. Vulkan/llama.cpp compilation has not started yet.
4. **Inference tests**: only after every native-test job passes, a second fail-fast matrix builds or restores the pinned inference runtime and runs real CPU inference plus CPU fallback tests. Every platform must pass before installer compilation begins. Verified runtime resources are archived with executable permissions preserved and passed to packaging.
5. **Desktop compile / packaging**: only after all inference jobs pass, a fail-fast matrix compiles the app (CI) or creates installers (release). Real Windows SCM lifecycle and macOS launchd lifecycle checks run against the resulting executable before its artifacts are accepted. For Linux AppImages, linuxdeploy changes inference ELF RUNPATH after the source runtime inventory was generated. A postbundle step refreshes only the packaged inventory hashes, retains the original AppImage runtime prefix, and repacks with appimagetool from the same Tauri builder cache. It re-extracts the result and verifies every runtime hash and that all other packaged file bytes/modes/symlinks are unchanged. Release jobs only then sign the complete final update assets and generate checksums; Debian packages keep their original verified runtime inventory.
6. **Draft assembly** (release only): after all three packaging jobs succeed, assemble a draft and signed update manifest. Published releases cannot be overwritten.

The matrices use `fail-fast: true`: a failing platform cancels queued and running peers in the same stage. Later stages stay skipped. Re-dispatching the same CI ref or release tag cancels its obsolete run. There is no separate CI dispatch needed before a release: its validation stages already cover the same checks. This avoids paying for the entire native pipeline twice.

The supported runners are Ubuntu 24.04 x64, Windows Server 2022 x64 and macOS 15 arm64. The native dependency/toolchain setup is shared in `.github/actions/setup-native`; inference SDKs are installed only in the inference stage when its exact runtime cache is missing. Cached Windows runtime tests also require the Vulkan loader for the primary executable: the workflow checks the system and bundled loader, installing the official SDK if neither is available. Linux always installs the small `libvulkan1` loader, including on cache hits. Exact hits are integrity-checked before use; a corrupt cache fails immediately rather than skipping verification or triggering an unexplained rebuild. Rust dependencies are cached across stages, with separate debug/test and release/packaging caches so that an existing test cache cannot prevent saving release dependencies. Failed jobs also preserve compiled dependencies; workspace application/test binaries stay excluded. The compiled inference runtime and its build tree have an OS/architecture cache keyed by `runtime.lock.json` plus its build recipe. macOS runtime cache keys also include `tailscale.runtime.lock.json` and the Tailscale preparation/verification scripts. Runtime resources are verified before testing and packaging. The pinned, content-verified smoke model has a separate shared cache. Cache misses rebuild or download normally; model weights are never release assets. Native inference reports remain available as workflow artifacts.

The build jobs have read-only repository access; only the final draft assembly job has `contents: write`. Signed app updates require the protected updater signing key and public verification key described in [UPDATES.md](UPDATES.md). No model host keys are required. The workflow must exist in GitHub before it can run; writing YAML files locally does not execute remote CI or publish a repository.

Native jobs avoid cross-architecture confusion between the GUI and its bundled inference executable. Runner labels were checked against [GitHub's supported images](https://github.com/actions/runner-images); availability can change. Intel Macs, Linux ARM64 and Windows ARM64 are not included in this release matrix.

## Make a release

1. Update the app version consistently in `package.json`, its npm lockfile, `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` and `src-tauri/tauri.conf.json`.
2. Run the relevant checks and inspect the native application. Record what was actually tested.
3. Commit source and lockfiles. Confirm that no model weights, credentials or generated binaries are staged.
4. Push the reviewed commit, create its matching tag (for example `v0.1.0`) and push that tag.
5. Manually start the Build release workflow with that tag, then wait for all release jobs. Download and validate the installers and checksum manifests from the draft.
6. Perform real startup, model load, GPU/CPU, library, download, tray, autostart and API-client checks on the target platforms.
7. Add the validation record and limitations to the draft. Publish it only after reviewing the resulting assets.

GitHub CI hosts generally do not expose a suitable dedicated GPU. The native runtime test checks real CPU inference, API context allocation, metrics and shutdown using an isolated configuration and a pinned small model. A passing run is not evidence that a particular GPU/backend, tray implementation or cold boot has been tested.

## Recovering packaging after an environment failure

The manual **Recover Windows and Linux packaging** workflow can finish an unpublished release when its macOS installer is already valid and Windows/Linux packaging failed. It requires the original release run ID and tag. The guard verifies the exact source commit, successful source checks, all three native and inference jobs, and the existing macOS package before allocating builders. It reuses that run's frontend/runtime artifacts, rebuilds only the Windows/Linux packages and assembles all three installers into the draft. The macOS files are preserved byte-for-byte. It cannot be used to bypass failed application checks or recover a different source revision.

## Signing and distribution limits

The initial workflow produces **unsigned** Windows installers. macOS bundles use **ad-hoc signing** (`signingIdentity: "-"`); they have no Developer ID signature and are **not notarized**. Ad-hoc signing supplies a local code signature, not a trusted publisher identity. Platform trust dialogs may appear. Checksums verify downloaded bytes; they do not supply publisher identity or notarization.

For normal public distribution, configure Developer ID signing and Apple notarization on macOS, and an appropriate Authenticode signing process on Windows. Keep certificates and passwords in protected repository/environment secrets, never in source or build logs. No signing identities have been provisioned by this repository. See [Tauri macOS signing](https://v2.tauri.app/distribute/sign/macos/) and [Windows signing](https://v2.tauri.app/distribute/sign/windows/).

The dedicated updater signing key is provisioned separately; it authenticates update packages and their versions, and does not substitute for those OS publisher identities. See [native app updates](UPDATES.md).

The pipeline is designed to create installable assets from one source tree. It does not promise bit-for-bit reproducible binaries: hosted runner images, stable Rust, SDKs and packaging tools evolve. Preserve build logs, exact toolchain versions and checksums for each released artifact. For a reinstall without Internet, archive the installers, complete model files and platform prerequisites described in [OFFLINE.md](OFFLINE.md).
