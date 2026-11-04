# Platform parity audit

Source audit updated 4 November 2026. Supported build targets are Windows x64,
Linux x64 and Apple Silicon macOS 13.3+. This document distinguishes implemented
adapters, earlier native checks and checks repeated for the current changes. A
shared implementation is not a claim that every driver, distribution or OS
version has been tested.

| Area | Implementation and platform differences |
| --- | --- |
| Provider API, model profiles, drafts, context and reasoning metadata | Shared core. Metal on macOS; Vulkan plus an independent CPU fallback on Windows/Linux. No model loads during the device probe. |
| Model discovery, download, pause/resume and deletion | Shared core and persistent download queue. Portable catalog filenames and case-preserving split GGUF paths. Download promotion requires hard links: NTFS/APFS/ext4 work; exFAT/FAT downloads are explicitly unsupported. Existing models can still be imported from those volumes. |
| Chat, Markdown, streaming, compaction and tokens | Shared interface and Rust core; no platform-specific feature omission identified. Exact token counts still depend on the provider returning usage/tokenizer data. |
| Internal/external providers, metadata and credentials | Shared HTTP/TLS and single-model metadata discovery. Unix private permissions and Windows restricted ACLs protect credentials. |
| File tools, projects, skills and internet | Shared tool paths with native home directories, path checks and private storage. Files remain subject to OS permissions. |
| Terminal tools | PowerShell on Windows, POSIX sh on macOS/Linux. Windows output is initialized as UTF-8 and does not open a console window. Windows Ask mode uses bundled Microsoft MXC native ProcessContainer confinement on supported Windows 11 desktops. Project commands can run directly with read-only local drives, project-only writes and no network. Unavailable confinement requires approval. Full access never grants administrator rights. |
| Desktop navigation, window and scrollbar controls | Shared navigation; macOS keeps native traffic lights and Windows/Linux controls stay on the right. Navigation uses the free left area. Native pointer sampling exists for all three systems. |
| Tray, app startup and provider before login | Ordinary provider startup uses the desktop user's process without administration. Before-login startup uses systemd on Linux, launchd on macOS, and an SCM bootstrap on Windows; the provider still runs as the installing user. The Windows bootstrap obtains that user's S4U token, loads the user's profile and removes administrative rights before starting the provider. It does not create a separate provider account or store the user's password. Linux tray availability depends on the desktop environment. |
| LAN and remote harnesses | Private LAN inference uses named API keys. Remote clients use SSH over the system Tailscale daemon; host firewall and tailnet access policies still apply. |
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

Before-login startup cannot unlock encrypted storage. FileVault requires the
initial disk unlock; Linux also needs the filesystems containing the app, data,
models and projects to be mounted and unlocked. A home unlocked only by desktop
login remains unavailable before that login. Windows S4U startup does not supply
reusable user credentials for EFS or Windows-authenticated network resources;
ordinary local-file access and internet HTTPS are separate capabilities. Entra-only
Windows identities are explicitly unsupported. The app reports detected startup
limitations; configured startup alone does not establish access to every resource.

Telemetry adapters now cover Apple Silicon temperature/activity, Windows
AMD/NVIDIA/Intel, Linux NVIDIA NVML and Linux Intel Sysman in addition to AMDGPU.
A driver must expose the corresponding supported sensor APIs; otherwise its
reading remains unknown. The native Intel/NVIDIA hardware combinations have not
all been exercised. See the exact [coverage matrix](PROFILES.md#telemetry-coverage-by-platform).

## Validation boundaries

Earlier native checks include full application type-checks and library tests on
Windows, actual GPU readings from the production Rust adapter, S4U
worker identity/file/tool checks, and sandbox escape tests in a transient limited
interactive-user task. The Mac sensor readers were exercised without elevation
on physical Apple Silicon. These are historical evidence recorded in
[validation evidence](VALIDATION.md), not new Windows/Linux runs for each change.

The 4 November audit ran on macOS only. Native tests cover process accounting,
memory-protection policies and runtime selection; a real busy child process
verified CPU sampling across startup. The full production monitor and memory
guardian modules also pass isolated Windows x64 and Linux x64 target compilation
with the unchanged GPU collector stubbed. This checks the platform-specific
branches in those modules, not the complete desktop app, Windows C++ bootstrap,
drivers or installers. macOS cleanup and Linux service-helper scenarios run in
unprivileged sandboxes with OS registration commands mocked. Browser layout and
pixel tests use Chromium/WebKit platform fixtures.

These checks do not establish that latest installers have passed a clean-machine
installation on all three platforms. Intel/NVIDIA sensor backends have ABI,
conversion and cross-target checks; no corresponding physical hardware was
available. No physical Windows or Linux host was available during the
4 November audit; their latest UI, boot behavior and driver readings were not
retested. No OS driver or provider startup policy was changed by these checks.
Temporary diagnostic tasks/processes are removed after their checks.

See [validation evidence](VALIDATION.md), [GPU compatibility](GPU_COMPATIBILITY.md)
and [release requirements](RELEASES.md).
