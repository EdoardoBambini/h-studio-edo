# Building and releasing

Release installers include the hStudio interface, Rust core and pinned llama.cpp runtime. Apple Silicon installers also include the optional Tailscale system CLI/daemon used for access before login. Users install the app and add a model; they do not compile or separately install llama.cpp, Go or Homebrew. GGUF model files are not bundled.

Generated binaries, runtime build directories, downloaded dependencies and release installers are ignored by git. Source, lockfiles, build scripts and license notices belong in the repository. Distribute binaries as GitHub Release assets, not source commits.

## Build prerequisites

Use Node.js 22 LTS, npm, a current Rust stable toolchain (at least 1.90), Git and the native Tauri build prerequisites. Engine preparation downloads pinned packages by default; CMake and GPU SDKs are needed only for explicit engine compilation. The lockfiles capture package versions; the host SDK and compiler also affect the result.

| Platform | Native requirements | Bundled inference backend |
|---|---|---|
| Linux x64 | GCC/Clang, WebKitGTK 4.1, GTK/AppIndicator dependencies | Dynamic CPU/Vulkan/CUDA, optional HIP |
| Windows x64 | Visual Studio C++ build tools, Windows SDK, WebView2 | Dynamic CPU/Vulkan/CUDA/HIP/SYCL |
| macOS arm64 (Apple Silicon, 13.3+) | Xcode command line tools and macOS SDK | Metal + CPU |

GPU SDKs are not required for default source launch or package acquisition. GPU
execution still requires a compatible installed driver. The dynamic core includes
scored CPU variants, so failure to load an optional graphics backend does not
prevent CPU inference. Source Auto downloads only applicable additions; CI
preparation includes every supported pinned module. CUDA 12 and 13 libraries are
isolated so the native driver/compute checks choose a compatible variant. Linux
SYCL is excluded because the pinned upstream package has a different static
layout. HIP requires the installed ROCm runtime; its presence in the bundle alone
does not make an unsupported AMD GPU usable. See [GPU compatibility](GPU_COMPATIBILITY.md).

Windows preparation copies only Microsoft-signed release VC14 runtime DLLs from
Visual Studio redistributable folders or the installed Windows runtime. It never
copies GPU driver DLLs. The build and redistribution must comply with the
applicable Visual Studio licence; see `scripts/licenses` for vendor terms/notices.

Apple Silicon packages require macOS 13.3 or newer. The pinned inference runtime uses the modern Accelerate LAPACK/BLAS interface introduced in 13.3; the app and its bundled executable use the same minimum OS version.

On Ubuntu 24.04:

```sh
sudo apt-get update
sudo apt-get install -y libwebkit2gtk-4.1-dev build-essential libssl-dev \
  libxdo-dev libayatana-appindicator3-dev librsvg2-dev patchelf libvulkan1
```

Linux release builds produce a Debian package and an optional AppImage. The Debian package keeps the provider executable and resources at persistent paths required by its before-login service. Temporary AppImage mounts are not a supported first-install service path; ordinary desktop inference works in the AppImage. The packages are built on Ubuntu 24.04; compatibility with older distributions is not guaranteed.

On Windows, use the Visual Studio C++ workload and Windows SDK for the Rust/Tauri
app. Ordinary runtime preparation does not install a GPU SDK. Explicit manual
engine compilation supports `node scripts/prepare-runtime.mjs --build --backend=vulkan`
(with the Vulkan SDK) or `--backend=cpu` (without a GPU SDK).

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

`runtime:prepare` acquires exact upstream release assets from `runtime.assets.lock.json`,
checks their sizes/SHA-256, stages them atomically and probes the pinned engine's
router, DFlash and Jinja support. Resources live under `src-tauri/resources/runtimes`.
The previous bundle is retained if acquisition or verification fails. Downloaded
archives are content-addressed under `.runtime-build/prebuilt`. Public downloads
never use the app's GitHub update token. The installed app runs packaged files;
it does not acquire a new runtime on startup.

`npm start` uses Auto acquisition. `node scripts/acquire-runtime.mjs --baseline`
prepares only CPU/Vulkan on Windows/Linux; `--all-backends` prepares the full
platform module set. CI preparation uses all backends. The complete Windows and
Linux download set is about 1.74 GB and 1.69 GB respectively before repeated cores
are removed. This is larger than the baseline and must pass the optional payload
packaging checks before a release. The dispatch-only runtime compatibility workflow
can test baseline CPU inference and, when requested, full NSIS/AppImage payload
compression/dependency handling without compiling the desktop app.

Manual engine compilation remains available with
`node scripts/prepare-runtime.mjs --build --backend=vulkan`. Compiler mode has
its own CMake/GPU SDK prerequisites and does not add the other dynamic backends.

On macOS, `runtime:prepare` also builds the system Tailscale component from the source revision in `tailscale.runtime.lock.json` (currently Tailscale **v1.104.4**, commit `27047635f237d1f3e0b08c0f487674757f30d2f7`). The recipe uses pinned **Go 1.27.3**, downloading its checksum-verified Apple Silicon archive into `.runtime-build/tailscale` when needed. It never installs Go globally. `npm start` performs the same preparation when resources are missing. The CLI, daemon, manifest and license notices are staged under `src-tauri/resources/tailscale` and remain ignored by git. `runtime:verify` checks the pinned revision, inventory and file hashes. The native app compiles in the manifest digest and checks the bundled files again before privileged setup; packaging checks verify those resources after bundling.

The installed app can configure its Tailscale launch daemon only after an explicit user confirmation and administrator authorization, followed by browser authentication. Building or merely launching the app does not install that daemon. Failed setup restores the previous runtime/state and GUI connection; the existing GUI profile is retained. Initial system sign-in may create a new tailnet node/IP, while later boots reuse the saved profile.

The native bundles appear under `src-tauri/target/release/bundle/`. Keep the entire bundle or use its installer; a lone GUI executable is not a complete installation. The application must be able to locate its resources after moving the installed app.

For frontend-only development, `npm run dev` provides the interface. Native filesystem, process and OS operations require the Tauri desktop runtime; a browser preview does not exercise those features.

## GitHub workflows

The CI and Build release entrypoints are **manual only**. Pushes, pull requests and tags do not start builds automatically. Both entrypoints reuse the same staged workflows:

1. **Release preflight** (release only): check the existing tag and commit, verify all five package/lockfile version entries, and validate updater configuration and perform a real signature with its protected key/password, checking the resulting key ID against the public key. A setup error stops here before native runners start.
2. **Source checks and frontend**: one Ubuntu job runs TypeScript, frontend/unit tests, build-script tests and the frontend build. The checked desktop and remote-chat assets are reused on every platform instead of rebuilt and retested three times.
3. **Windows startup permissions** run alongside the source gate, using both Windows PowerShell 5.1 (the app’s host) and PowerShell 7. Both gates must pass before a fail-fast Linux/Windows/macOS matrix checks the remaining OS service helpers, runs Rust tests and verifies pinned download resume. Runtime acquisition has not started yet.
4. **Inference tests**: only after every native-test job passes, a second fail-fast matrix acquires or restores the pinned inference runtime and runs real CPU inference plus CPU fallback tests. Every platform must pass before installer compilation begins. Verified runtime resources are archived with executable permissions preserved and passed to packaging.
5. **Desktop compile / packaging**: only after all inference jobs pass, a fail-fast matrix compiles the app (CI) or creates installers (release). Real Windows SCM lifecycle and macOS launchd lifecycle checks run against the resulting executable before its artifacts are accepted. For Linux AppImages, linuxdeploy changes inference ELF RUNPATH after the source runtime inventory was generated. A postbundle step refreshes only the packaged inventory hashes, retains the original AppImage runtime prefix, and repacks with appimagetool from the same Tauri builder cache. It re-extracts the result and verifies every runtime hash and that all other packaged file bytes/modes/symlinks are unchanged. Release jobs only then sign the complete final update assets and generate checksums; Debian packages keep their original verified runtime inventory.
6. **Draft assembly** (release only): after all three packaging jobs succeed, assemble a draft and signed update manifest. Published releases cannot be overwritten.

The matrices use `fail-fast: true`: a failing platform cancels queued and running peers in the same stage. Later stages stay skipped. Re-dispatching the same CI ref or release tag cancels its obsolete run. There is no separate CI dispatch needed before a release: its validation stages already cover the same checks. This avoids paying for the entire native pipeline twice.

The supported runners are Ubuntu 24.04 x64, Windows Server 2022 x64 and macOS 15
arm64. Native toolchain setup is shared in `.github/actions/setup-native`; default
inference preparation installs no GPU SDK. Caches are keyed by the engine and
asset locks plus acquisition/extraction recipes and the Tailscale lock. Exact
cache hits are integrity-checked before use. Rust dependencies are cached with
separate debug and release keys; the pinned smoke model has a separate cache.

Linux AppImage packaging uses the verified bundled library paths and the pinned
Tauri linuxdeploy version's exclusions for host graphics/ROCm SONAMEs. Required
CPU/core/OpenSSL dependencies still fail if missing. This retains optional GPU
modules without bundling a builder's graphics driver or requiring a GPU on CI.
The postbundle inventory refresh still covers linuxdeploy's ELF RUNPATH changes.
The current macOS resource layout is not recursively re-signed by Tauri; an
actual outer ad-hoc signing check preserves the upstream runtime file hashes.
Moving runtime code into Frameworks or introducing new signing steps must include
an updated inventory/signing validation.

The universal NSIS/AppImage/Debian checks are explicit, more expensive workflow options;
a baseline hosted CPU pass does not validate their package sizes or any GPU's
throughput. The Linux payload check also builds a minimal Debian package with
gzip level 6, matching Tauri's data-archive compression, then extracts it and
verifies every runtime inventory hash. Its staging tree hardlinks the original
resources; linuxdeploy modifies only the separate AppImage copy. This checks
actual compressed size without relying on archive-size estimates or deduplication.
Release packaging remains gated by native/inference checks and must
also fit GitHub's asset and the installer's format limits.

Windows uses `src-tauri/nsis/installer-hooks.nsh` to override Tauri's solid
compression with per-file zlib at level 6. The universal runtime's expanded tree exceeds
2 GiB and triggers NSIS's temporary solid-data mapping limit before compression.
Per-file compression avoids that combined mapping. zlib keeps compression time
practical for the full runtime payload; the resulting download can be larger
than LZMA. Every individual file and the
final compressed installer must still remain below NSIS's 2 GiB boundary. The
payload probe includes the same production hook, measures the compressed size
and verifies all extracted runtime hashes. See the [upstream NSIS issue](https://sourceforge.net/p/nsis/bugs/1284/).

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
