# Building and releasing

Release installers include the hStudio interface, Rust core and pinned llama.cpp and stable-diffusion.cpp runtimes for text and image inference. Apple Silicon installers also include the optional Tailscale system CLI/daemon used for access before login. Users install the app and add a model; they do not compile or separately install llama.cpp, Go or Homebrew. GGUF model files are not bundled.

Generated binaries, runtime build directories, downloaded dependencies and release installers are ignored by git. Source, lockfiles, build scripts and license notices belong in the repository. Distribute binaries as GitHub Release assets, not source commits.

The audited Vulkan module adds per-device ReBAR detection and genuine Auto/On/Off
allocation overrides. Windows/Linux package builds require that verified module;
it is built once and reused by the release pipeline. See
[runtime policy and component distribution](RUNTIME_POLICY.md) for the engine
pin, source-launch fallback, receipts and verification boundaries.

## Build prerequisites

Use Node.js 22 LTS, npm, a current Rust stable toolchain (at least 1.90), Git and the native Tauri build prerequisites. Engine preparation downloads pinned packages by default; CMake and GPU SDKs are needed for native engine/module compilation, including the Windows/Linux release builders; end-user source launches can acquire verified packages instead. The lockfiles capture package versions; the host SDK and compiler also affect the result.

| Platform | Native requirements | Bundled inference backend |
|---|---|---|
| Linux x64 | GCC/Clang, WebKitGTK 4.1, GTK/AppIndicator dependencies | Dynamic CPU/Vulkan baseline |
| Windows x64 | Visual Studio C++ build tools, Windows SDK, WebView2 | Dynamic CPU/Vulkan baseline |
| macOS arm64 (Apple Silicon, 13.3+) | Xcode command line tools and macOS SDK | Metal + CPU |

GPU SDKs are not required for default source launch or package acquisition. GPU
execution still requires a compatible installed driver. Both source and release
preparation include the CPU/Vulkan baseline on Windows/Linux, or Metal on macOS.
Optional vendor modules are offered from inside the app after hardware and
runtime checks. They are not included indiscriminately in every installer.
The CPU core remains usable when no supported GPU is available.

The app obtains only explicitly requested, version-matched acceleration
components into its managed data. Existing compatible runtime libraries can be
used; drivers and global SDKs are not installed by hStudio. CUDA variants are
isolated, SYCL is offered only with verified Windows Intel GPU support, and HIP
requires the installed ROCm runtime and a supported target. See
[GPU compatibility](GPU_COMPATIBILITY.md).

Windows preparation selects one compatible x64 VC14 set from the signed
Microsoft files in a Visual Studio redistributable folder or System32. Every
copied DLL comes from the same directory and version. The staged engine must
start and enumerate devices without developer SDK directories on `PATH` before
the existing runtime is replaced. GPU driver DLLs are never copied. The build
and redistribution must comply with the applicable Visual Studio licence; see
`scripts/licenses` for vendor terms and notices.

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
never use the app's GitHub update token. The installed app starts with these
packaged files; optional acceleration setup inside the app is explicit, bounded
and separate from app installation.

`npm start`, `npm run runtime:prepare`, and CI all use the same baseline.
`node scripts/acquire-runtime.mjs --auto` and `--all-backends` remain explicit
advanced acquisition tools for engine diagnostics; they are not standard release
preparation. Normal preparation also rejects an expanded cached runtime as a
baseline match, so previously downloaded CUDA/HIP/SYCL files cannot silently
inflate an installer. The `npm run tauri -- build` wrapper also prepares the
baseline when it finds an expanded vendor cache, preserving deliberate manual
CPU/static Vulkan/Metal builds. CLI help does not change runtime files. The
dispatch-only compatibility workflow verifies baseline CPU inference and
dependencies without compiling the desktop app.

Manual engine compilation remains available with
`node scripts/prepare-runtime.mjs --build --backend=vulkan`. Compiler mode has
its own CMake/GPU SDK prerequisites and does not add the other dynamic backends.

On macOS, `runtime:prepare` also builds the system Tailscale component from the source revision in `tailscale.runtime.lock.json` (currently Tailscale **v1.104.4**, commit `27047635f237d1f3e0b08c0f487674757f30d2f7`). The recipe uses pinned **Go 1.27.3**, downloading its checksum-verified Apple Silicon archive into `.runtime-build/tailscale` when needed. It never installs Go globally. `npm start` performs the same preparation when resources are missing. The CLI, daemon, manifest and license notices are staged under `src-tauri/resources/tailscale` and remain ignored by git. `runtime:verify` checks the pinned revision, inventory and file hashes. The native app compiles in the manifest digest and checks the bundled files again before privileged setup; packaging checks verify those resources after bundling.

The installed app can configure its Tailscale launch daemon only after an explicit user confirmation and administrator authorization, followed by browser authentication. Building or merely launching the app does not install that daemon. Failed setup restores the previous runtime/state and GUI connection; the existing GUI profile is retained. Initial system sign-in may create a new tailnet node/IP, while later boots reuse the saved profile.

The native bundles appear under `src-tauri/target/release/bundle/`. Keep the entire bundle or use its installer; a lone GUI executable is not a complete installation. The application must be able to locate its resources after moving the installed app.

### macOS disk image

The initial installer uses Tauri's native DMG layout: a 720 × 460 Finder window,
128-point hStudio and Applications icons, and a neutral custom background with
a drag arrow. The source artwork and generated background are under
`src-tauri/bundle`; regenerate them with `node scripts/generate-dmg-background.mjs`
when changing the design. Positions in `tauri.macos.conf.json` must match the
artwork. The release packaging step sets `TAURI_BUNDLER_DMG_IGNORE_CI=true` so
the bundler writes the Finder layout on CI as well as on a developer Mac.

Finder's drag operation does not run an installation callback. The release
app therefore offers installer cleanup on the first manual launch of its
Applications copy, after verifying the matching mounted image. Ejection uses
normal disk unmounting; choosing cleanup moves only that DMG to Trash. Keeping
the image is supported. Source launches, background provider startup and updater
relaunches skip this flow. Updates retain the signed `.app.tar.gz` path.

This layout follows the [Tauri DMG configuration](https://v2.tauri.app/distribute/dmg/)
and the [create-dmg Finder layout](https://github.com/create-dmg/create-dmg).
It does not alter code signing, notarization or macOS platform trust checks.

For frontend-only development, `npm run dev` provides the interface. Native filesystem, process and OS operations require the Tauri desktop runtime; a browser preview does not exercise those features.

## GitHub workflows

The CI and Build release entrypoints are **manual only**. Pushes, pull requests and tags do not start builds automatically. Both entrypoints reuse the same staged workflows:

1. **Release preflight** (release only): check the existing tag and commit, verify all five package/lockfile version entries, and validate updater configuration and perform a real signature with its protected key/password, checking the resulting key ID against the public key. For private GitHub update repositories, verify that the embedded update token exists and can read releases before packaging. Public repositories and custom public update feeds require no embedded token. A setup error stops here before native runners start.
2. **Source checks and frontend**: one Ubuntu job runs TypeScript, frontend/unit tests, build-script tests and the frontend build. The checked desktop and remote-chat assets are reused on every platform instead of rebuilt and retested three times.
3. **Windows startup permissions** run alongside the source gate, using both Windows PowerShell 5.1 (the app’s host) and PowerShell 7. Both gates must pass before a fail-fast Linux/Windows/macOS matrix checks the remaining OS service helpers, runs Rust tests and verifies pinned download resume. Runtime acquisition has not started yet.
4. **Inference tests**: only after every native-test job passes, a second fail-fast matrix acquires or restores the pinned inference runtime and runs real CPU inference plus CPU fallback tests. Every platform must pass before installer compilation begins. Verified runtime resources are archived with executable permissions preserved and passed to packaging.
5. **Desktop compile / packaging**: only after all inference jobs pass, a fail-fast matrix compiles the app (CI) or creates installers (release). Real Linux systemd/PolicyKit and Windows SCM lifecycle checks run against the resulting executable. macOS release checks use the signed app bundle and verify the production system-domain installer, user-owned private logs, boot check and control channel before artifacts are accepted. The hosted Linux fixture first restores secure permissions on its fixed system-directory ancestors; GitHub images deliberately make `/usr/share` writable for tool setup. This test-only preparation does not weaken the production installer or change contained files. For Linux AppImages, linuxdeploy changes inference ELF RUNPATH after the source runtime inventory was generated. A postbundle step refreshes only the packaged inventory hashes, retains the original AppImage runtime prefix, and repacks with appimagetool from the same Tauri builder cache. It re-extracts the result and verifies every runtime hash and that all other packaged file bytes/modes/symlinks are unchanged. Release jobs only then sign the complete final update assets and generate checksums; Debian packages keep their original verified runtime inventory.
6. **Draft assembly** (release only): after all three packaging jobs succeed, assemble a draft and signed update manifest. Published releases cannot be overwritten.

When runtime inputs are explicitly reused, one lightweight successful job replaces inference setup and testing; it creates no skipped dependency. The expensive packaging matrix uses the default success condition, without an `always()` override. The matrices use `fail-fast: true`: a failing platform cancels queued and running peers in the same stage. Later stages stay skipped. Re-dispatching the same CI ref or release tag cancels its obsolete run. There is no separate CI dispatch needed before a release: its validation stages already cover the same checks. This avoids paying for the entire native pipeline twice.

To validate a replacement before touching an existing release, dispatch **Build release** with its existing `tag`, `build_only: true` and `candidate_ref` set to the complete 40-character candidate commit. Leave `artifacts_run_id` empty for a full validation and packaging run. The candidate's package versions must still match the tag; the tag must exist but remains unchanged. This mode produces the usual signed installer artifacts and skips draft assembly, without modifying releases or their assets. Normal release mode still requires the checked-out commit to match the version tag and refuses to overwrite published releases. Review and verify the staged installers before any separate replacement procedure. Already-installed copies with the same version require manual reinstallation; the updater offers only newer versions.

The supported runners are Ubuntu 24.04 x64, Windows Server 2022 x64 and macOS 15
arm64. Native toolchain setup is shared in `.github/actions/setup-native`; default
inference preparation installs no GPU SDK. Caches are keyed by the engine and
asset locks plus acquisition/extraction recipes and the Tailscale lock. Exact
cache hits are integrity-checked before use. Rust dependencies are cached with
separate debug and release keys; the pinned smoke model has a separate cache.

Linux AppImage packaging uses the verified bundled library paths and the pinned
Tauri linuxdeploy version's exclusions for host graphics/ROCm SONAMEs. Required
CPU/core/OpenSSL dependencies still fail if missing. This keeps the Vulkan baseline portable without bundling a builder's graphics
driver or requiring a GPU on CI.
The postbundle inventory refresh still covers linuxdeploy's ELF RUNPATH changes.
The current macOS resource layout is not recursively re-signed by Tauri; an
actual outer ad-hoc signing check preserves the upstream runtime file hashes.
Moving runtime code into Frameworks or introducing new signing steps must include
an updated inventory/signing validation.

The previous all-vendor payload probes and custom NSIS compression hook were
removed with that distribution mode. Standard installers contain the small
baseline and use the normal Tauri packaging path. Optional components are
verified and stored separately by the native app, rather than added to release
assets. Complete desktop packaging still needs platform installation checks and
must remain within GitHub's asset and installer-format limits.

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
