# Platform parity audit

Source audit: 30 October 2026. Supported build targets are Windows x64, Linux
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
| Terminal tools | PowerShell on Windows, POSIX sh on macOS/Linux. Windows output is initialized as UTF-8 and does not open a console window. The current Windows Ask mode still requires approval for every shell command; the native project sandbox is not implemented there. Full access never grants administrator rights. |
| Desktop navigation, window and scrollbar controls | Shared navigation; macOS keeps native traffic lights and Windows/Linux controls stay on the right. Navigation uses the free left area. Native pointer sampling exists for all three systems. |
| Tray, app startup and provider before login | Native adapters exist for all three platforms. Necessary systemd/PolicyKit, launchd and Windows SCM/account differences remain. Linux tray availability depends on the desktop environment. |
| LAN, VPN/public HTTPS, certificate trust | Shared authenticated listeners and TLS handling. Client trust steps use each OS certificate store; network/firewall and router policies can still require setup. |
| RAM/VRAM protection and model-fit estimates | Shared policy with native counters. Unified/dedicated topology comes from detected adapter capabilities, including in Discover; it is not inferred from the OS name. |
| GPU utilization, temperature and power | Driver/API-dependent. See the explicit [telemetry coverage](PROFILES.md#home-telemetry). Unavailable sensors remain unknown; they are not replaced by rated power or estimates. |
| Installation | Packaged apps include inference binaries. Windows handles WebView2 through the installer; Linux .deb declares runtime dependencies. Development tools are not end-user requirements. Unsigned Windows and unnotarized macOS packages still have OS trust prompts. |

## Remaining implementation gaps

Windows project-shell confinement is not yet bundled. Microsoft MXC is a
candidate for compatible updated Windows 11 systems, but has not been integrated
or validated by this audit. See [agent permissions](AGENT.md#permissions).

Remaining sensor integrations include macOS temperature, Windows Intel power
and vendor-specific Intel/NVIDIA telemetry on Linux. Telemetry coverage varies
by driver and vendor, beyond the intentional OS service differences. The absence of a reading is a stated capability gap, not
proof that the OS forbids implementing it.

## Validation boundaries

This audit includes shared unit tests, Windows-specific module type checks and
browser layout checks with explicit platform/native-window fixtures. The CPU
fallback was also exercised with real inference and an absent-loader fixture.
It does not establish that the latest installers have passed a clean-machine
installation on all three platforms. Windows GPU measurements still need a
physical-device check; native Windows CI checks do not supply a Radeon sensor.
No native Windows machine was available for that audit.
No operating-system GPU driver, firewall or remote-access service was changed.

See [validation evidence](VALIDATION.md), [GPU compatibility](GPU_COMPATIBILITY.md)
and [release requirements](RELEASES.md).
