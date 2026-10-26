# Llama Deck

**Your local model runtime, under your control.**

Llama Deck is a desktop model runner for Linux, macOS and Windows. It includes
llama.cpp, manages its inference processes, and serves an OpenAI-compatible API
to coding agents such as OpenCode, Pi and DeepSeek Harness.

Install the app, choose or download a GGUF model, then click **Use model**.
There is no separate inference executable to install, no cloud account required
for local inference, and no embedded coding harness.

## What it does

- Start and stop the bundled engine; expose selected models through a local API.
- Scan chosen folders, including LM Studio's model library, without moving weights.
- Read GGUF metadata, identify auxiliary files, and validate complete shard groups.
- Search Hugging Face, choose a quantization, and download an immutable revision.
- Resume partial downloads, reserve disk space, and verify published SHA-256 hashes.
- Show actual CPU/RAM, supported GPU telemetry, inference slots, token rates and logs.
- Copy provider configurations for OpenCode, Pi and DeepSeek Harness, locally or via SSH.
- Choose window-at-login, tray behavior and inference startup separately.

Model weights and generated application/runtime binaries are **not committed**.
The same Rust core and React interface are built natively for each platform.

## Status

Version **0.1.2** is an initial implementation. The core has passed local Rust
checks and real inference with the bundled macOS engine, including model scanning,
allocated context, live metrics, API-origin restrictions and shutdown. The real
Hub downloader has been tested with an immutable file, a resumed partial transfer,
SHA verification and refusal to overwrite existing models. See
[validation](docs/VALIDATION.md) for evidence and platform limits.

The current server is intentionally not migrated or replaced by installing this
repository. Llama Deck manages only the runtime it starts; its default API port is
`8082`, and it refuses to take over an occupied port.

## Using a release

1. Install the native package for your operating system.
2. Open **Model library** and add a folder containing GGUF files, or use **Discover**.
3. Click **Use model**. The app exposes the model and starts its included engine.
4. Open **Connections** and copy the configuration for your preferred harness.

The default API is `http://127.0.0.1:8082/v1`. A model loads on demand, with one
main model resident at a time. For remote clients, use an SSH tunnel rather than
exposing the administrative API to an untrusted network.

Inference works without Internet once the app and model are present. Catalog
search and new downloads contact Hugging Face only when requested. There is no
required LM Studio installation, analytics service, account, online license check,
or automatic model/runtime updater.

## Build from source

Use Node.js 22.15+ and Rust 1.90+. Install the operating-system prerequisites from
[Tauri's documentation](https://v2.tauri.app/start/prerequisites/) and CMake.
Linux/Windows Vulkan builds also require the Vulkan SDK/compiler; the workflows
show the exact native build environment.

```sh
npm ci
npm run runtime:prepare
npm run tauri -- dev
```

`runtime:prepare` builds the pinned engine in `runtime.lock.json`: Metal on macOS,
Vulkan plus CPU on Linux/Windows. Generated sources, binaries and licenses are
kept in ignored build/resource directories. The desktop build verifies the runtime
hashes before packaging, so an empty or wrong-platform engine cannot be shipped
accidentally.

```sh
npm run check
npm test
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run tauri -- build
```

Optional real inference smoke test (downloads a pinned 105 MB test model):

```sh
npm run test:runtime
```

See [release builds](docs/RELEASES.md) for Windows PowerShell equivalents and the
three native GitHub Actions targets. Publisher signing and notarization require the distributor's
certificates. Initial macOS packages are ad-hoc signed and unnotarized; Windows
installers are unsigned.

## Deliberate boundaries in 0.1

- Startup switches apply to the **user login session**. No privileged pre-login
  daemon or boot service is installed.
- Public Hub repositories are supported; gated/private model sign-in is not implemented.
- Downloading individual split GGUF shards is disabled; import complete groups instead.
- Download folders must support hard links (for example NTFS, APFS or ext4);
  unsupported destinations such as exFAT are rejected before transferring weights.
- Draft models and projectors are recognized, but per-model speculative-decoding and
  multimodal profile editors are not implemented yet.
- GPU statistics depend on the OS/driver. Unsupported values are shown as unavailable.
- llama.cpp slots are inference activity, not full conversation histories owned by clients.

## Documentation

- [Architecture and trust boundaries](docs/ARCHITECTURE.md)
- [Harness connections](docs/CONNECTIONS.md)
- [Release builds](docs/RELEASES.md)
- [Offline use and reproducibility](docs/OFFLINE.md)
- [Validation](docs/VALIDATION.md)

Application source: MIT. Bundled llama.cpp and third-party components keep their
own licenses; runtime builds include their notices. Model weights keep their
publisher's license and are never included in the application repository.
