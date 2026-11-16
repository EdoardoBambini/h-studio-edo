# Run the source on Ubuntu 24.04

The following builds and runs the native app without publishing or installing a
new release. Run it as your normal desktop user, not with `sudo`.

## One-time prerequisites

Install native development dependencies with OS administrator authentication:

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libssl-dev \
  libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev \
  librsvg2-dev patchelf libvulkan1 \
  curl git ca-certificates
```

Install Node.js 22.15+ from [Node.js](https://nodejs.org/en/download) and Rust 1.90+
through [rustup](https://rustup.rs/), then reopen the terminal. The distro's older
Node/Rust packages may not meet these minimum versions. Check `node --version`
and `rustc --version` before compiling.

## Update and launch

Before updating or rebuilding the native core, click **Stop provider** in the app.
If **Provider before login** is enabled, turn it off as well so its retained
chat/control owner stops before rebuilding. Close the old desktop app, then use
the source checkout:

```sh
cd /path/to/h-studio
git pull --ff-only
npm run start
```

The first launch downloads the checksum-pinned text inference baseline.
Subsequent runs verify and reuse it. Optional text acceleration is managed
inside the app after checking installed hardware and libraries. The text
runtime needs no CMake or GPU SDK.
The native app owns the engine. Keep this terminal open during development. Editing the frontend updates
the interface; restart `npm run start` to rebuild Rust changes. The launcher
adds the standard `~/.cargo/bin` toolchain location to its child PATH, installs
locked npm dependencies when needed and prepares missing/outdated runtime files.
Once the one-time prerequisites are installed, only `npm run start` is needed
from the checkout. Git updates remain explicit.

For image generation, install CMake once with `sudo apt-get install cmake`.
`npm start` then prepares the pinned image engine automatically and reuses it
on later launches. Install `libvulkan-dev` and `spirv-headers` to include Vulkan.
The image build downloads a checksum-pinned shader compiler with packed INT8
support into its build cache. A source launch can fall back to the system
compiler or CPU if those components are unavailable. Use
`npm run image-runtime:prepare` to retry the accelerated build. Installed
releases already include the engine and use the system GPU driver.

Desktop login startup is disabled in `tauri dev`: its interface depends on the
Vite development server. Unrelated settings changes preserve any existing login
entry. The headless Linux boot service remains available in development.

To compile the engine explicitly instead, install CMake and the chosen GPU SDK
(`cmake ninja-build libvulkan-dev glslc spirv-headers` for Vulkan on Ubuntu), then
run `npm start -- --build-runtime --runtime-backend=vulkan`. A manual CPU-only
build uses `--runtime-backend=cpu` and needs no GPU SDK.

For a stable executable built locally, prepare the full CPU/Vulkan image
bundle with the development tools above, then build without an installer:

```sh
npm run image-runtime:prepare
npm run tauri -- build --no-bundle
```

Do not start this alongside another hStudio instance on the same API port.
Other inference software can still compete for the same GPU memory even when
it uses another API port.

## Profiles and existing model files

Add each existing model directory in **Models → Add → Model folder** or in
**Models settings → Folders**. A folder is scanned without moving
or duplicating weights. Complete main GGUF models are configured automatically; select
a helper in **Model settings → Auxiliaries → Acceleration**. The helper need not share a folder with its
main model. It must remain readable at its configured path.

An ordinary Qwen profile and a DFlash profile can refer to the same Qwen GGUF with
different API aliases and context/draft settings. The external harness selects the
alias. The provider keeps up to its configured loaded-model capacity (two by
default). It can release an idle profile when memory is needed; selecting an
alias in chat loads it only when a message is submitted. The provider control
panel also offers explicit manual Load/Unload.

## Runner lifecycle and startup before graphical login

The app opens directly without installing a service or requesting administrator
approval. **Start provider**, the tray and **Start provider with app** launch the
bundled engine as your user. Stop releases inference while keeping the hChat
owner available; explicit Quit also closes the ordinary background owner.
Closing into the tray keeps it running.

**Provider before login** is the first Desktop startup option and is off by default.
Stop the runner before changing it. Enabling it explicitly installs/enables the
systemd service and scoped controls through the OS approval dialog, leaving the
runner stopped. Start and Stop then control that service without further
approval. Other startup switches are on and locked while boot mode is enabled.

Turning the option off removes the unit, PolicyKit integration, fixed helper and
managed locks/caches. It restores your desktop startup choices and returns all
ordinary controls to the desktop runner. Models, downloads, credentials, settings
and source remain available. Cancelling approval preserves the previous
mode; unrelated unsaved settings stay available separately.

Only optional boot startup requires systemd, PolicyKit and persistent binary,
runtime and data paths. Use the native package or a stable source build for that
feature; temporary AppImage mounts cannot host it. Ordinary inference works
without this integration. A LUKS disk must still be unlocked before boot services
can read it; the runner cannot bypass encryption.

Stop the provider before rebuilding source and turn off **Provider before login**
if active. Reopen the rebuilt app, re-enable that option if needed and press Start.
The app handles the selected owner; no terminal service command is required.
Desktop login startup requires a stable native build because a development UI
depends on its Vite server. See [service management](SERVICES.md) for all OSes.

Unsaved settings use a floating bottom action bar, outside the page layout.
**Cancel** discards the draft; **Save changes** applies it. Both remain reachable
while scrolling. Immediate startup changes already applied by their own switches
are saved separately and are not undone by cancelling an unrelated draft.

## Existing inference software

Before testing hStudio, stop any other inference runner that competes for its
API ports or GPU memory. Keep existing weights and configuration until the new
setup has been validated; model folders can be scanned in place.


## GTK tray warning on Wayland

`gtk_widget_get_scale_factor: assertion 'GTK_IS_WIDGET (widget)' failed` was
reproduced independently of hStudio with GTK 3.24.41 and Ayatana AppIndicator
0.5.93 on Ubuntu/Wayland. When StatusNotifierWatcher is absent or starts late,
Ayatana falls back to deprecated GtkStatusIcon. GTK's image-update function asks
for the scale factor before checking its null image widget.

This affects the legacy tray path and can affect tray scale/visibility; it is not
an inference/model error. An AppIndicator-only program works with the GNOME
watcher present, and reproduces the warning on a private D-Bus bus without it.
GDB confirms the GTK → Ayatana call stack; no app or service configuration was
changed. The warning is also present in Ubuntu update-notifier logs.

Do not suppress all GTK warnings or force X11 globally to hide it. A complete fix
belongs in the toolkit/fallback tray backend; the app retains its working tray.
Primary source: [GTK null-check order](https://github.com/GNOME/gtk/blob/3.24.41/gtk/deprecated/gtkstatusicon.c#L1334-L1343)
and [Ayatana fallback](https://github.com/AyatanaIndicators/libayatana-appindicator/blob/0.5.93/src/app-indicator.c#L1371-L1459).

### GTK schema crash when starting from a Snap editor

A terminal opened by VS Code Snap can export Snap-specific GTK modules, GSettings
schemas and desktop-data search paths. A native GTK application then mixes those
with the host's GTK and may abort with a missing `antialiasing` key.

`npm start` removes only inherited Snap-runtime entries from the child process's
GTK/schema/library paths. Host paths, ROCm libraries, the Wayland/X11 session,
accessibility modules and application-data locations are retained. It does not
modify GNOME settings, schema files or the terminal's own environment, and does
not force the X11 backend. Windows and macOS environments are unchanged.

On the affected Ubuntu 24.04 machine, a native `gtk_init_check()` probe reproduced
the fatal error using the VS Code terminal environment and initialized
successfully with the cleaned environment on Wayland. No window or provider was
started by that probe. Direct `npm run tauri -- dev` bypasses this source-launcher
cleanup; use `npm start` from a Snap editor's terminal.
