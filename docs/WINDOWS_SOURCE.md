# Running from source on Windows

Install Node.js 22.15+, Git and Rust 1.90+ with the MSVC toolchain. Native source builds also need:

- Visual Studio C++ Build Tools, including **Desktop development with C++** and the Windows SDK.
- CMake, available in the terminal's `PATH`.
- The LunarG Vulkan SDK for the default Vulkan runtime.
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

## CMake not found

`spawn cmake ENOENT` means that the current process cannot find `cmake.exe`; it does not indicate a model or GPU error.

Install CMake once:

```powershell
winget install --exact --id Kitware.CMake
```

Close and reopen the terminal so it inherits the updated PATH. If using the CMake graphical installer instead, enable its option to add CMake to PATH. If CMake is already installed, ensure its `bin` directory is in PATH.

From the repository directory:

```powershell
cmake --version
npm start
```

The launcher prepares the pinned runtime when needed and then opens the app. It does not install native system tools or request administrative access implicitly. The first compilation may take several minutes. A packaged release already includes the runtime and does not need these build tools.

An npm warning about the user configuration key `python` is separate from a CMake failure. It is an old npm configuration entry; changing it does not resolve a missing CMake executable.

## MSBuild FTK1011 / VCEnd during Vulkan compilation

The nested Vulkan shader build can exceed the path length supported by MSBuild's file tracker. The underlying `FTK1011` error can be followed by `MSB8066` and a missing batch label `VCEnd`.

The runtime preparation script uses a short build directory under `%LOCALAPPDATA%\h-studio-build`, separated by checkout, architecture and backend. Runtime sources stay in `.runtime-build/llama.cpp`. Both are generated caches, not source files.
