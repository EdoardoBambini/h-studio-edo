# Running from source on Windows

Install Node.js 22.15+, Git and Rust 1.90+ with the MSVC toolchain. Native source builds also need:

- Visual Studio C++ Build Tools, including **Desktop development with C++** and the Windows SDK.
- CMake, available in the terminal's `PATH`.
- The LunarG Vulkan SDK for the default Vulkan runtime.
- Microsoft Edge WebView2 for the desktop interface.

See [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) and [runtime build prerequisites](RELEASES.md).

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
