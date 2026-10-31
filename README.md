# H Studio

H Studio is a desktop model runner for Linux, Apple Silicon macOS and Windows.
It bundles llama.cpp and serves an OpenAI-compatible API to external coding agents.
It includes an optional agent workspace for chat and project work using those same profiles.

Add a model folder or download a GGUF, enable its **API profile**, and start the
runner. Requests select the profile by its API alias. The router loads that model
on demand and replaces the previous resident model when necessary. There is no
manual model-loading action in the interface.

## Features

- A bundled, pinned llama.cpp runtime with native Metal, Vulkan and CPU backends.
- Folder scanning, including LM Studio downloads, without copying model weights.
- Multiple API profiles per model, each with its own alias, context allocation
  (app default: 32K) and inference options; optional draft-model associations for supported speculative decoding.
- Live Hugging Face search, pagination, quantization selection, and transparent
  memory planning with separate weight, KV-cache and working-buffer estimates.
- Resumable, revision-pinned downloads with size, free-space and SHA-256 checks.
- Runner state, machine telemetry, inference activity, token rates and logs.
- A chat workspace with a compact composer, per-chat permission modes, model and
  project changes, lazy skills, public web tools and prompt-overhead estimates.
- Centralized connection setup with detected LAN addresses, credentials,
  complete SSH commands and multi-profile client exports.
- LAN HTTP sharing with an API key; remote inference through SSH and Tailscale.
- A dedicated, switchable loopback endpoint for SSH tunnels.
- Desktop login startup and optional native startup before login on all three platforms.

Model weights and compiled application/runtime binaries are **not committed**.
The same Rust core and React interface build natively on the three supported platforms.

## Use

1. Open **Model library** and add a GGUF folder, or use **Discover**.
2. Create an **API profile**, choose its model and alias, and enable the profile.
   Profiles hold context, sampling and optional draft settings. Models themselves
   are files, not harness entries; a draft alone is not a chat model.
3. Start the runner. Starting the router does not load model weights.
4. Open **Connect**, choose **This computer**, **Same network**, or **Remote client**, and follow the setup steps.
5. Select a profile in the external harness, or open **Agent** to work in H Studio.

## Updating from the previous name

Close the previous app and disable its **Provider before login** and desktop
autostart entries before installing H Studio. The new package, executable and
service identifiers use `h-studio` / `hstudio`.

On first launch, H Studio imports profiles, conversations, download history,
credentials and paired-device registrations when its new data directory is empty.
Model files stay at their existing paths and are not copied. Previous data remains
intact. Startup entries need to be enabled again in H Studio; old service
registrations are not copied. Existing LAN keys and remote-chat cookies remain
accepted. Harness exports now use the provider ID `h-studio`.

The private API defaults to `http://127.0.0.1:8082/v1`. Keep it on loopback.
For another computer on a trusted LAN, enable LAN HTTP (default `8083`) and copy
its URL and API key. VPN and internet use HTTPS (default `8443`); existing SSH
access can also forward the private API.
A private VPN plus HTTPS is recommended outside the LAN. See
[connection setup](docs/CONNECTIONS.md) and [secure access](docs/REMOTE_ACCESS.md).

Local inference works offline once the app and complete model artifacts are present.
Search and new downloads use Hugging Face. No hosted account, license activation,
analytics service, or automatic model/runtime updater is required.

Installing the app does not take over an existing runner or occupied port. Stop
any competing runner before starting H Studio. Configure boot startup in Settings.

## Run from source

Use Node.js 22.15+ and Rust 1.90+. Install the native prerequisites described in
[Tauri's documentation](https://v2.tauri.app/start/prerequisites/), plus CMake.
Linux and Windows Vulkan builds also need Vulkan development tools. Windows setup and CMake troubleshooting are covered in [Windows source setup](docs/WINDOWS_SOURCE.md). The CI
workflow records the native build dependencies.

```sh
npm run start
```

This installs dependencies when missing or changed, verifies/prepares the bundled
runtime, then compiles and opens the native app. Subsequent launches reuse the
dependencies and runtime. The frontend updates live; Rust is rebuilt on launch
(`--no-watch`). Keep the terminal open and use Ctrl+C to stop the dev session.
Native OS prerequisites remain a one-time setup. The launcher does not pull Git
changes or install system services. Only opening Vite in a browser does not start
the Rust core. Low-level commands remain available for separate build steps.

See [Linux source setup](docs/LINUX_SOURCE.md) for a complete Ubuntu setup and
[release builds](docs/RELEASES.md) for other platforms. The supported release
matrix is Linux x64, Windows x64 and macOS arm64; Intel Mac builds are excluded.

To regenerate platform icon resources after editing the shared SVG, use
`npm run icons:generate`. See [application icons](docs/APP_ICONS.md).

```sh
npm run check
npm test
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo fmt --manifest-path src-tauri/Cargo.toml --check
npm run build
```

Optional actual CPU inference test with the bundled engine and a pinned 105 MB model:

```sh
npm run test:runtime
```

These source changes do not require creating a release or committing build outputs.
See [validation](docs/VALIDATION.md) for what has actually been tested.

## Limits

- Normal inference runs as your user without service installation or administrator
  approval. Optional **Runner before login** installs the native system service;
  turning it off removes that integration and restores normal desktop operation.
  Start/Stop use the selected runner consistently. Stop before changing modes.
  Encrypted disks still need unlocking during boot. See [runner lifecycle](docs/SERVICES.md).
- The public catalog supports public, ungated repositories; no Hugging Face sign-in
  or license-acceptance flow is implemented.
- Individual split GGUF downloads are disabled; import complete shard groups.
- Download destinations must support hard links, such as ext4, APFS or NTFS.
- Memory labels estimate whether weights and working memory fit. They do not
  guarantee speed, compatibility, a specific context size or successful GPU allocation.
- Slots describe inference work, not complete conversations or client workspaces.
- GPU telemetry depends on OS and driver support; unavailable values remain unavailable.

## Documentation

- [Integrated agent, skills and token costs](docs/AGENT.md)
- [Architecture and trust boundaries](docs/ARCHITECTURE.md)
- [Models, profiles and defaults](docs/PROFILES.md)
- [Harness connections](docs/CONNECTIONS.md)
- [Chat from another device](docs/CHAT_REMOTE.md)
- [Secure network access](docs/REMOTE_ACCESS.md)
- [Linux source setup](docs/LINUX_SOURCE.md)
- [Discovery estimates](docs/DISCOVERY.md)
- [Offline use](docs/OFFLINE.md)
- [Release builds](docs/RELEASES.md)
- [Validation](docs/VALIDATION.md)

Application source: MIT. Bundled components retain their own licenses and notices.
Model weights retain their publisher's license and are never included in the repository.

Platform coverage and remaining gaps are recorded in the [platform parity audit](docs/PLATFORM_PARITY.md).
