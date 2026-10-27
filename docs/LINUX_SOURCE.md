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

Before updating or rebuilding the native core, click **Stop runner** in the app.
This ends the complete runner process, including its control socket and network
listeners. Close the old desktop app, then use the source checkout:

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

## Runner lifecycle and startup before graphical login

On a native Linux installation or persistent source build with systemd, the app
checks its runner service when it opens. If setup is missing or incomplete, it
shows **Install runner service** (or **Finish setup**) before other controls.
Only this explicit installation needs OS administrator approval. It installs the
service and narrowly scoped controls for your account; it does not start the
runner or enable boot startup. An existing installation keeps its running and
boot states when upgraded. Cancelling approval leaves setup available to retry.

**Start runner** starts the app's single managed runner. On Linux, an installed
systemd unit runs that same process. The desktop controls it through a private,
same-user Unix socket; it does not launch a second inference engine.
**Stop runner** terminates the whole headless process, its engine and listeners.
No idle background controller is left behind. Starting again uses the same
configured runner, even when its unit is installed but currently stopped.
Start, Stop, tray actions and **Start the runner with the app** never install or
rewrite a service and never request administrator approval. If setup is missing,
automatic startup stops and the app shows setup instead of an implicit prompt.

**Runner before login** is the first Desktop startup option and is off by default.
It applies immediately using the permissions established during setup and
configures future OS boot startup only. It does not request another password or
start or stop the current runner. Missing permissions require explicit setup
repair instead of falling back to another administrative installer.
When enabled, the other desktop startup options are on and locked: open the app at
login, start in the tray, start the runner with the app, and keep running when the
window closes. Turning boot startup off leaves those values on and editable.
Unrelated unsaved settings remain available to save or discard separately.

Closing the window with **Keep running when the window closes** enabled hides it
to the tray. **Quit Llama Deck** stops the complete runner and exits the desktop
app. If a runner is already active when the app opens, the app reuses it.

The boot unit runs as your user with the same settings and model paths. Keep the
configured binary and runtime resources at stable paths. AppImage temporary mounts
are unsuitable for persistent boot startup; use a native package or a stable local
build. After source changes, use **Stop runner** before rebuilding and **Start
runner** from the rebuilt app. No separate service restart command is needed.

Portable AppImages without an existing native service and Linux systems without
systemd keep the integrated desktop runner; no separate service setup is needed.
Before-login startup requires a native installation or persistent source build
on Linux with systemd. An AppImage can reuse an already configured native runner,
but it cannot install or manage that native boot integration from a temporary
mount. macOS and Windows also currently use the integrated desktop runner and
support app startup at login, without Linux service setup or Linux privileges.

A LUKS-encrypted system disk must still be unlocked at boot. The service can start
after that unlock, before the graphical desktop login; it cannot bypass encryption.

The **Danger zone** at the bottom of Settings can uninstall the native runner
service. Confirming stops the runner, disables its boot/login startup and removes
only its system integration. OS approval is needed to remove root-owned service
files; models, app settings, downloads and source files are kept. Save or cancel
pending settings edits before uninstalling. Afterwards the app returns to runner
setup. Cancelling OS approval keeps the previous service and login state.

Unsaved settings use a floating bottom action bar, outside the page layout.
**Cancel** discards the draft; **Save changes** applies it. Both remain reachable
while scrolling. Immediate startup changes already applied by their own switches
are saved separately and are not undone by cancelling an unrelated draft.

## Existing inference software

Before testing Llama Deck, stop any other inference runner that competes for its
API ports or GPU memory. Keep existing weights and configuration until the new
setup has been validated; model folders can be scanned in place.
