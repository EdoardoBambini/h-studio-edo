# Running from source on Windows

Install Node.js 22.15+, Git and Rust 1.90+ with the MSVC toolchain. Native source builds also need:

- Visual Studio C++ Build Tools, including **Desktop development with C++** and the Windows SDK.
- Microsoft Edge WebView2 for the desktop interface.

See [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) and [runtime build prerequisites](RELEASES.md).

## Update and launch

From the checkout, use `npm start`. Before updating or rebuilding Rust, stop the
provider and close the existing app. If **Provider before login** is enabled,
turn it off from Settings first: stopping inference alone leaves its system
chat/control owner running and can keep Windows from replacing the executable.
After reopening the rebuilt app, enable before-login mode again if needed.

```powershell
git pull --ff-only
npm start
```

## Cargo not found

`failed to run cargo metadata: program not found` means Cargo is unavailable. Install Rust with the default MSVC toolchain:

```powershell
winget install --exact --id Rustlang.Rustup
```

Close and reopen the terminal, then check `cargo --version` and `rustc --version` (Rust 1.90 or newer) before running `npm start` again. The launcher also searches `%USERPROFILE%\.cargo\bin`, or `%CARGO_HOME%\bin` for a custom installation.

## Optional engine compilation

Ordinary `npm start` downloads checksum-pinned upstream text runtime packages.
The text runtime needs no CMake, CUDA/ROCm/oneAPI development packages or
Vulkan SDK. The same CPU/Vulkan baseline is used for source and release builds. Optional GPU
components are offered inside the app only after checking the installed hardware
and driver; source startup does not download them automatically. Without a
working GPU backend, the dynamic core uses CPU.

For image generation, install CMake. `npm start` automatically prepares the
pinned image engine and adds Vulkan when its SDK is present. CPU is available
as a fallback. A failed image build leaves the text runtime available.

The additional hStudio Vulkan allocation module is downloaded separately when
published, or built if the SDK is already present. Before it has been published,
a source checkout without that SDK uses the upstream runtime and cannot force
the Vulkan workaround Off. Packaged apps contain the patched module already;
see [runtime policy](RUNTIME_POLICY.md).

To compile the engine yourself, install CMake and the selected backend's SDK, then use:

```powershell
npm start -- --build-runtime --runtime-backend=vulkan
# A CPU-only manual build does not need a GPU SDK:
npm start -- --build-runtime --runtime-backend=cpu
```

### CMake not found during explicit compilation

`spawn cmake ENOENT` means that the current process cannot find `cmake.exe`; it does not indicate a model or GPU error.

Install CMake once:

```powershell
winget install --exact --id Kitware.CMake
```

Close and reopen the terminal so it inherits the updated PATH. If using the CMake graphical installer instead, enable its option to add CMake to PATH. If CMake is already installed, ensure its `bin` directory is in PATH.

From the repository directory:

```powershell
cmake --version
npm start -- --build-runtime --runtime-backend=vulkan
```

The launcher verifies or acquires the pinned runtime and then opens the app. It does not install native system tools or request administrative access implicitly. The first Rust/Tauri compilation may take several minutes. Packaged releases already include their inference runtime, so users do not need these development tools.

An npm warning about the user configuration key `python` is separate from a CMake failure. It is an old npm configuration entry; changing it does not resolve a missing CMake executable.

## MSBuild FTK1011 / VCEnd during explicit Vulkan compilation

The nested Vulkan shader build can exceed the path length supported by MSBuild's file tracker. The underlying `FTK1011` error can be followed by `MSB8066` and a missing batch label `VCEnd`.

The runtime preparation script uses a short build directory under `%LOCALAPPDATA%\h-studio-build`, separated by checkout, architecture and backend. Runtime sources stay in `.runtime-build/policy-source-<commit>`. Both are generated caches, not source files.
