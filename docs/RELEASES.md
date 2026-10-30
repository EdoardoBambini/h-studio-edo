# Building and releasing

Release installers include the Llama Deck interface, Rust core and pinned llama.cpp runtime. Users install the app and add a model; they do not compile or separately install llama.cpp. GGUF model files are not bundled.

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
cargo test --locked --manifest-path src-tauri/Cargo.toml
npm run test:runtime
npm run tauri -- build
```

`runtime:prepare` compiles the pinned llama.cpp commit and stages its runtime resources under `src-tauri/resources/runtimes`. It requires Internet access the first time to obtain source, unless the required source has already been archived. This is a build-time operation. The installed release runs its packaged runtime locally.

The native bundles appear under `src-tauri/target/release/bundle/`. Keep the entire bundle or use its installer; a lone GUI executable is not a complete installation. The application must be able to locate its resources after moving the installed app.

For frontend-only development, `npm run dev` provides the interface. Native filesystem, process and OS operations require the Tauri desktop runtime; a browser preview does not exercise those features.

## GitHub workflows

`.github/workflows/ci.yml` runs only when manually started from GitHub Actions. Pushes and pull requests do not start CI automatically. Three native jobs run frontend checks, Rust tests, real CPU inference through the bundled runner, and a desktop compile without installers. The Windows job also exercises real SCM registration, authenticated control, Start/Stop and removal; the macOS job exercises a temporary user-domain launchd job:

- Ubuntu 24.04 x64.
- Windows Server 2022 x64.
- macOS 15 arm64.

The compiled runtime and its build tree are cached by operating system, architecture and the hash of `runtime.lock.json` plus its build script. A UI edit can reuse that exact engine; changing the pinned revision or build recipe produces a new cache key. Runtime resources are still verified before tests and packaging. The pinned smoke model has a separate content-verified cache shared across platforms. Cache misses rebuild or download normally. Each native inference test saves a small validation report as a workflow artifact; no model weights are attached to the release.

`.github/workflows/release.yml` runs only when manually dispatched with an existing version tag. Pushing a tag does not start a release build. It verifies that the tag matches `package.json` and the checked-out commit. Each native job builds installers, creates SHA-256 manifests and uploads temporary workflow artifacts. A final job assembles a **draft** GitHub Release after every platform job succeeds. It refuses to overwrite a published release.

The build jobs have read-only repository access; only the final draft assembly job has `contents: write`. Signed app updates require the protected updater signing key and public verification key described in [UPDATES.md](UPDATES.md). No model host keys are required. The workflow must exist in the GitHub repository before it can run; writing these YAML files locally does not execute remote CI or publish a repository.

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

## Signing and distribution limits

The initial workflow produces **unsigned** Windows installers. macOS bundles use **ad-hoc signing** (`signingIdentity: "-"`); they have no Developer ID signature and are **not notarized**. Ad-hoc signing supplies a local code signature, not a trusted publisher identity. Platform trust dialogs may appear. Checksums verify downloaded bytes; they do not supply publisher identity or notarization.

For normal public distribution, configure Developer ID signing and Apple notarization on macOS, and an appropriate Authenticode signing process on Windows. Keep certificates and passwords in protected repository/environment secrets, never in source or build logs. No signing identities have been provisioned by this repository. See [Tauri macOS signing](https://v2.tauri.app/distribute/sign/macos/) and [Windows signing](https://v2.tauri.app/distribute/sign/windows/).

The dedicated updater signing key is provisioned separately; it authenticates update packages and their versions, and does not substitute for those OS publisher identities. See [native app updates and private repository access](UPDATES.md).

The pipeline is designed to create installable assets from one source tree. It does not promise bit-for-bit reproducible binaries: hosted runner images, stable Rust, SDKs and packaging tools evolve. Preserve build logs, exact toolchain versions and checksums for each released artifact. For a reinstall without Internet, archive the installers, complete model files and platform prerequisites described in [OFFLINE.md](OFFLINE.md).
