# hStudio

hStudio runs local text and image models on Linux, Windows and Apple Silicon
macOS. It bundles llama.cpp and stable-diffusion.cpp behind one provider, exposes
OpenAI-compatible APIs for external harnesses, and includes hChat with file,
terminal and web tools.

## Run locally

### Prerequisites

- Git, [Node.js 22.15+](https://nodejs.org/en/download) and
  [Rust 1.90+](https://rustup.rs/).
- [Tauri's native prerequisites](https://v2.tauri.app/start/prerequisites/) for
  your operating system. See the complete [Linux](docs/LINUX_SOURCE.md) or
  [Windows](docs/WINDOWS_SOURCE.md) setup instructions.
- macOS: Apple Silicon, macOS 13.3+ and the Xcode command-line tools.

```sh
git clone https://github.com/hammon5tl/h-studio.git
cd h-studio
npm start
```

`npm start` installs locked JavaScript dependencies when needed, prepares the
pinned inference runtime and opens the native app. It downloads the small verified
CPU/Vulkan baseline on Windows/Linux, or Metal on macOS, then compiles the app's
Rust core. Later launches reuse verified files. Optional GPU acceleration is
managed from the app, with the same explicit setup flow as installed releases.
The text runtime needs no Vulkan SDK, CUDA toolkit or CMake. Rust and the
native desktop prerequisites are still required. The launcher does not
install OS development tools or request administrator access.

Vulkan Auto/On/Off uses a small hStudio-specific module. Source launches acquire
it when publicly available, or build it when the SDK is already present. Until
then, source launches retain the upstream Vulkan default and cannot force Off.
Installed packages include the module. See [runtime policy](docs/RUNTIME_POLICY.md).

Compiling llama.cpp itself is optional. On Windows/Linux,
`npm start -- --build-runtime --runtime-backend=vulkan` uses the source-build path
and requires CMake plus that backend's development dependencies.
See [release builds](docs/RELEASES.md).

Image generation is bundled in installed builds. From source, `npm start`
verifies and reuses the pinned image engine or builds it once with CMake and
the native C++ toolchain. Linux and Windows use CPU and add Vulkan when its
development tools are present. macOS uses Metal. Text inference is available
if the image engine cannot be prepared. Use `--image-runtime-cpu-only` to
prepare the CPU engine explicitly on Linux or Windows, or
`--skip-image-runtime` to skip preparation for that launch.

Keep the terminal open. Frontend changes update live; restart `npm start` for
Rust changes. Stop the provider and close the previous app before rebuilding.
If **Provider before login** is enabled, turn it off first so the old system
owner also releases the executable; enable it again from the rebuilt app if needed.
Use Ctrl+C to end the development session. Source updates remain explicit:

```sh
git pull --ff-only
npm start
```

Opening the Vite page alone does not run the native core. See
[release builds](docs/RELEASES.md) for packaging, runtime details and CI.

## Install a release

Download an installer from [GitHub Releases](https://github.com/hammon5tl/h-studio/releases/latest).

| Platform | Package |
| --- | --- |
| macOS 13.3+, Apple Silicon | DMG |
| Windows x64 | NSIS installer (`.exe`) |
| Linux x64 | Debian package or AppImage |

Release packages include the inference runtime. Node.js, Rust, CMake and the
GPU SDKs are not needed for ordinary use. GPU acceleration still requires a
compatible OS graphics driver. Windows/Linux releases include CPU and Vulkan;
macOS uses Metal. Where another backend is appropriate, the app offers to obtain
only its compatible components. Already usable drivers and runtime libraries are
retained. See [GPU compatibility](docs/GPU_COMPATIBILITY.md).

## Getting started

1. Open **Models** to find and download a GGUF model, or use **Add → Model folder**
   to scan files you already have.
2. The model is configured automatically. Click its card in **Models** to open
   its settings. Use the **Variants** submenu in its three-dot or right-click
   menu to open a variant or create one without duplicating model files.
   The settings dialog’s **Info** tab contains the model metadata.
3. Click the provider status in the top bar and choose **Start provider** in its
   control panel. Model weights load when a message or inference request uses a
   model, or when you explicitly choose **Load** in the panel. Selecting a
   model or opening a chat does not load it.
4. Open **hChat** to chat, or **Home → API access** to connect an external harness.
   **Home → Overview** shows provider status, resources and runtime logs.

The [user manual](docs/USER_MANUAL.md) is also available from the **?** button in
the desktop app. Its offline task guides include a searchable index, illustrated
flows and links to the app's pages and controls. It covers models, chat, remote
access, startup and troubleshooting.

## Features

- Bundled, pinned llama.cpp with CPU/Vulkan on Windows/Linux and Metal on macOS.
- Hardware-aware optional GPU acceleration, prepared from the app without a global SDK installation.
- Folder scanning, including existing LM Studio model folders, without copying weights.
- Automatic per-model settings with context, sampling, vision and draft models; optional named variants.
- Image generation from text chats through a configurable system skill, using an installed local image model or a compatible remote endpoint.
- Hugging Face search for chat and image models, per-file memory guidance for
  GGUF chat models and resumable, verified downloads.
- On-demand loading, configurable model residency, manual Load/Unload and an adjustable inactivity timeout.
- RAM/VRAM monitoring, memory protection, inference activity and runtime logs.
- Chat with internal or external OpenAI-compatible models, project tools,
  approval modes, skills and automatic conversation compaction.
- Inline references to websites, local files and app destinations in desktop chat; shared chats retain web links and conversation attachments.
- MCP integrations with progressive tool discovery, private local-server setup, OAuth and skill imports.
- Paired browser chat over a trusted LAN or Tailscale, including mobile devices.
- Harness setup for the same computer, trusted LAN HTTP or SSH over Tailscale.
- Desktop startup and optional native provider startup before login.
- Signed in-app updates for supported release packages.

Normal inference runs as your user without an administrative service.
**Provider before login** is optional and requires OS authorization to install
its system integration. Start/Stop controls the selected provider consistently.
See [service lifecycle](docs/SERVICES.md).

## Network access

The default local endpoint is `http://127.0.0.1:8082/v1`.
**Same network** enables an authenticated HTTP gateway, normally on port `8083`;
use it only on a trusted private network.
**Anywhere** uses SSH over Tailscale and a dedicated loopback endpoint.
It needs no public domain, certificate import or router forwarding.
Browser **Chat sharing** is separate from harness API access and uses device
pairing. See [connections](docs/CONNECTIONS.md) and
[remote chat](docs/CHAT_REMOTE.md).

Local inference works offline once the app and complete model files are present.
Search, new downloads, web tools and external hosted models need their respective
network services. Models and compiled app/runtime binaries are not committed.

## Development checks

```sh
npm run check
npm test
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml --check
```

An optional real CPU inference suite prepares a pinned 105 MB test model:

```sh
npm run test:runtime
```

Use `npm run icons:generate` after editing the shared SVG; see
[application icons](docs/APP_ICONS.md). Keep generated models, binaries and
installers outside Git. [Validation](docs/VALIDATION.md) records exercised
behavior and remaining platform limits. The [functional audit](docs/reports/2026-11-08-functional-audit.md)
separates real application workflows from automated suites and simulated UI fixtures.

## Limitations

- Releases target Linux x64, Windows x64 and macOS arm64. Intel Macs are excluded.
- The catalog supports public, ungated repositories; it has no Hugging Face
  sign-in or license-acceptance flow. Import complete split GGUF groups manually.
- Download destinations require hard links, such as ext4, APFS or NTFS.
- Memory estimates do not guarantee speed, model support or successful allocation.
  Larger context consumes more memory.
- GPU telemetry depends on the OS and driver; unavailable readings remain unavailable.
- Before-login operation requires persistent app/model paths and accessible
  storage. Encrypted disks still need their normal boot unlock.

## Documentation

- [User manual](docs/USER_MANUAL.md)
- [Custom marketplaces and package formats](docs/MARKETPLACES.md)
- [Model settings and variants](docs/PROFILES.md)
- [Chat, tools, skills and token usage](docs/AGENT.md)
- [Harness connections](docs/CONNECTIONS.md)
- [Chat from another device](docs/CHAT_REMOTE.md)
- [Network security](docs/REMOTE_ACCESS.md)
- [Model discovery and memory estimates](docs/DISCOVERY.md)
- [Startup and services](docs/SERVICES.md)
- [Disk unlock and resource access](docs/STARTUP_ACCESS.md)
- [App updates](docs/UPDATES.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Interface design system](docs/UI-DESIGN-SYSTEM.md) and [typography](docs/UI-TYPOGRAPHY.md)
- [Offline use and backups](docs/OFFLINE.md)
- [Platform coverage](docs/PLATFORM_PARITY.md)
- [Provider implementation comparison](docs/PROVIDER-COMPARISON.md)
- [Release notes](docs/releases/0.2.1.md)

## Contributing and reporting problems

Open an [issue](https://github.com/hammon5tl/h-studio/issues) with the app version,
OS, GPU/driver, steps to reproduce, expected behavior and relevant error logs.
Remove API keys, pairing links and private content before sharing diagnostics.
For a code change, describe its behavior and the checks run in the pull request.

## License

Application source is [MIT-licensed](LICENSE). Bundled components retain their
own licenses and notices. Model weights retain their publisher's license and
are not included in the repository.
