# Platform parity audit

Source audit and native follow-up: 30 October 2026. Supported build targets are Windows x64, Linux
x64 and Apple Silicon macOS 13.3+. This document distinguishes implemented
adapters from features exercised on physical hardware. A shared implementation
is not a claim that every driver, distribution or OS version has been tested.

| Area | Implementation and platform differences |
| --- | --- |
| Provider API, model profiles, drafts, context and reasoning metadata | Shared core. Metal on macOS; Vulkan plus an independent CPU fallback on Windows/Linux. No model loads during the device probe. |
| Model discovery, download, pause/resume and deletion | Shared core and persistent download queue. Portable catalog filenames and case-preserving split GGUF paths. Download promotion requires hard links: NTFS/APFS/ext4 work; exFAT/FAT downloads are explicitly unsupported. Existing models can still be imported from those volumes. |
| Chat, Markdown, streaming, compaction and tokens | Shared interface and Rust core; no platform-specific feature omission identified. Exact token counts still depend on the provider returning usage/tokenizer data. |
| Internal/external providers, metadata and credentials | Shared HTTP/TLS and single-model metadata discovery. Unix private permissions and Windows restricted ACLs protect credentials. |
| File tools, projects, skills and internet | Shared tool paths with native home directories, path checks and private storage. Files remain subject to OS permissions. |
| Terminal tools | PowerShell on Windows, POSIX sh on macOS/Linux. Windows output is initialized as UTF-8 and does not open a console window. Windows Ask mode uses bundled Microsoft MXC native ProcessContainer confinement on supported Windows 11 desktops. Project commands can run directly with read-only local drives, project-only writes and no network. Unavailable confinement requires approval. Full access never grants administrator rights. |
| Desktop navigation, window and scrollbar controls | Shared navigation; macOS keeps native traffic lights and Windows/Linux controls stay on the right. Navigation uses the free left area. Native pointer sampling exists for all three systems. |
| Tray, app startup and provider before login | Native adapters exist for all three platforms. Necessary systemd/PolicyKit, launchd and Windows SCM/account differences remain. Linux tray availability depends on the desktop environment. |
| LAN, VPN/public HTTPS, certificate trust | Shared authenticated listeners and TLS handling. Client trust steps use each OS certificate store; network/firewall and router policies can still require setup. |
| RAM/VRAM protection and model-fit estimates | Shared policy with native counters. Unified/dedicated topology comes from detected adapter capabilities, including in Discover; it is not inferred from the OS name. |
| GPU utilization, temperature and power | Driver/API-dependent. See the explicit [telemetry coverage](PROFILES.md#home-telemetry). Unavailable sensors remain unknown; they are not replaced by rated power or estimates. |
| Installation | Packaged apps include inference binaries. Windows handles WebView2 through the installer; Linux .deb declares runtime dependencies. Development tools are not end-user requirements. Unsigned Windows and unnotarized macOS packages still have OS trust prompts. |

## Conditional limits

Windows project-shell isolation requires native ProcessContainer support on a
compatible, updated Windows 11 desktop. The app probes support and starts the
actual shell before allowing automatic project commands. A non-interactive
Session 0 host can reject PowerShell initialization even on a supported build;
it requires approval instead of an unconfined automatic retry. No account,
service, helper executable or host ACL grant is installed for the sandbox.
See [agent permissions](AGENT.md#permissions).

Telemetry adapters now cover Apple Silicon temperature/activity, Windows
AMD/NVIDIA/Intel, Linux NVIDIA NVML and Linux Intel Sysman in addition to AMDGPU.
A driver must expose the corresponding supported sensor APIs; otherwise its
reading remains unknown. The native Intel/NVIDIA hardware combinations have not
all been exercised. See the exact [coverage matrix](PROFILES.md#telemetry-coverage-by-platform).

## Validation boundaries

The follow-up includes the full application type-check and library tests on
Windows, actual GPU readings from the production Rust adapter, and
sandbox escape tests in a transient limited interactive-user task. The Mac
sensor readers were exercised without elevation on physical Apple Silicon.
Browser layout and pixel tests cover Chromium/WebKit platform fixtures.

These checks do not establish that latest installers have passed a clean-machine
installation on all three platforms. Intel/NVIDIA sensor backends have ABI,
conversion and cross-target checks; no corresponding physical hardware was
available. Linux's physical window manager was not exercised while the dual-boot
PC was running Windows. No OS driver or provider startup policy was changed.
The temporary diagnostic tasks/processes were removed after the checks.

See [validation evidence](VALIDATION.md), [GPU compatibility](GPU_COMPATIBILITY.md)
and [release requirements](RELEASES.md).
