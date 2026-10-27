# Run the source on Ubuntu 24.04

The following builds and runs the native app without publishing or installing a
new release. Run it as your normal desktop user, not with `sudo`.

## One-time prerequisites

Install native development dependencies with OS administrator authentication:

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libssl-dev \
  libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev \
  librsvg2-dev patchelf cmake ninja-build libvulkan-dev glslc spirv-headers \
  curl git ca-certificates
```

Install Node.js 22.15+ from [Node.js](https://nodejs.org/en/download) and Rust 1.90+
through [rustup](https://rustup.rs/), then reopen the terminal. The distro's older
Node/Rust packages may not meet these minimum versions. Check `node --version`
and `rustc --version` before compiling.

## Update and launch

With a clean clone:

```sh
cd /path/to/llama-deck
git pull --ff-only
npm ci
npm run runtime:prepare
npm run tauri -- dev
```

The first runtime build compiles the pinned Vulkan/CPU engine. Subsequent runs
reuse its cache. The native app owns the engine; no external llama.cpp installation
is used. Keep this terminal open during development. Editing the frontend updates
the interface; Rust changes rebuild the core.

Desktop login startup is disabled in `tauri dev`: its interface depends on the
Vite development server. Unrelated settings changes preserve any existing login
entry. The headless Linux boot service remains available in development.

For a stable executable built locally, without creating an installer/release:

```sh
npm run tauri -- build --no-bundle
```

Do not start this alongside another Llama Deck instance on the same API port.
The default port differs from the older `llama-local` service's port, but both
runners still compete for the same GPU memory.

## Profiles and existing model files

Add each existing model directory in Settings. A folder is scanned without moving
or duplicating weights. Enable API profiles for complete main GGUF models; select
a helper in the profile's draft field. The helper need not share a folder with its
main model. It must remain readable at its configured path.

An ordinary Qwen profile and a DFlash profile can refer to the same Qwen GGUF with
different API aliases and context/draft settings. The external harness selects the
alias. Only one main profile is resident at a time; switching aliases can unload
and reload weights.

## Startup before graphical login

On a systemd Linux host, the **Runner before login** action installs Llama Deck's
own system service after a normal polkit administrator prompt. The service runs
as your user, with the same settings and model paths. The desktop GUI controls
that process through a private, same-user Unix socket; it does not launch a second
engine. Closing the GUI leaves the service running. **Stop runner** still stops
inference explicitly.

The service points to the application binary and runtime resources used at
installation. Keep those paths available. With a source build, install the service
from a stable build path and restart it after rebuilding. AppImage temporary
mounts are unsuitable for a persistent boot service; use a native package or a
stable source build. Other supported OSes currently use desktop-login startup.

After updating source, restart both the desktop app and its background service
from matching builds before saving settings. An older native desktop can still
read status and control inference, but incompatible settings writes are rejected
to preserve fields introduced by the newer build.

A LUKS-encrypted system disk must still be unlocked at boot. The service can start
after that unlock, before the graphical desktop login; it cannot bypass encryption.

## Retire an older service

First verify Llama Deck's model catalog and one actual completion, then update the
harness base URL to Llama Deck's port/HTTPS endpoint. To disable the old service
and its boot startup:

```sh
sudo systemctl disable --now llama-local.service
systemctl is-enabled llama-local.service
systemctl is-active llama-local.service
```

Expected results are `disabled` and `inactive` (those status commands return a
nonzero exit status for these expected states). Keep old model files and working
configuration until the replacement has been validated; disabling a service does
not delete them.
