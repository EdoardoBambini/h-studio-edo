# Validation

## Release review, 31 October 2026

The 0.2.0 review removes unused Connect health checks, obsolete connection/chat CSS and native commands superseded by the unified remote-chat setup. TypeScript now rejects unused locals and parameters. Older split LAN/Tailscale sharing preferences migrate to the single Chat remotely switch; installation/login still require an explicit action. Paired-device layouts wrap long names, and an explicitly started setup continues being checked when changing tabs.

Local validation passed: 163 frontend tests, production desktop/chat bundles, all script tests, 236 macOS and 232 Linux native tests, macOS service-removal fixtures and real bundled CPU inference/API/headless/agent checks on macOS. Native tests corrected two SSE fixture assumptions about TCP chunk boundaries and buffered pre-revocation frames. GPU-specific and clean-install behavior remain dependent on the target machine; hosted tests do not certify a particular GPU.

A Windows diagnostic reproduced the old shell timeouts without a native build: cleaned-environment cmdlet autoload took 23–28 seconds serially and timed out under parallel startup. Prioritizing the running Windows PowerShell’s own built-in module directory reduced warm cmdlet startup to 250–280 ms and passed the parallel comparison. The shared scoped/unscoped launcher retains its environment allowlist, containment and cancellation; a real cmdlet regression test exercises the corrected path.

The idle-model smoke fixture now uses the pinned runtime’s three-second generation budget with newline-constrained output. It still requires real nonstreaming inference beyond the idle threshold, successful output, sleeping under passive dashboard polling and subsequent reload, without making CI duration depend on generating a fixed 2,048 tokens. Actual runs passed on macOS and Linux CPU.

The tiny-model agent smoke now uses deterministic sampling and a constrained READY response on the real runtime, with tools disabled for that basic transport fixture. It checks exact streamed/final output, nonzero reported token usage and exactly one request; tool loops and compaction keep their separate regression tests. The entire inference script passed twice on macOS and twice on Linux limited to two CPUs/workers.

Release Actions now gate source/frontend, native tests, real inference, installers and draft assembly in order. Matrices cancel sibling jobs on failure. Frontend assets and verified runtime archives are reused; version/signing checks happen before native jobs. Both CI and release remain manual to avoid consuming minutes on each push.

## Chat rendering, structured tools and external models, 29 October 2026

Chat and reasoning use CommonMark/GFM via react-markdown and remark-gfm, including
headings, inline formatting, lists, tables and fenced code. Raw HTML stays text,
links are restricted to HTTP(S), and model images remain explicit links rather
than automatic requests. Native triple-click selection is restricted to the
clicked Markdown block within its message. Stable copy callbacks avoid reparsing
older Markdown messages on each streamed chunk. The agent UI is loaded as a
separate bundle so its Markdown dependencies do not enlarge the initial shell.

The model picker separates internal/external models. OpenAI-compatible external
connections persist independently of chats, use a per-chat selection, and work
with the internal runner stopped. Add and Edit connection support optional API
keys, protected custom headers and a manually known context limit. Saved secrets
remain native; blank edit fields preserve them unless explicitly removed.
Registry deletion keeps conversation history and requires choosing another model.
HTTPS uses public and native OS roots with hostname verification; local HTTP is
restricted to loopback/private IP endpoints. Native Anthropic/Gemini formats are
not translated. Windows private credential ACL setup and its native-root loader
were crosscompiled, but an actual Windows app/OS trust import was not exercised.

Sidebar context menus rename and permanently delete chats. Deletion removes the
session, stale atomic-save temporary files, in-memory entry and UI drafts. Stale
list responses are epoch-guarded and filtered so they cannot restore a deleted
row. There is no application trash or undo; no forensic disk-erasure guarantee
is made. Runner controls show Start runner/Runner online, with a restrained green
online treatment. The stopped-runner control is shared with the composer on its
project/tools row; external inference is never gated by the internal runner.

The XML tool output was traced to legacy tool settings and a prompt that
lacked the current tool contract. The UI now detects stale native capability flags
and requests a rebuilt desktop restart. The pinned parser is explicitly enabled
in runtime arguments and model presets. Only structured assistant tool_calls
execute: every function's schema is validated before execution. Plain XML,
examples, malformed/incomplete tool calls and interrupted streams never become
commands. Tool-call fragments update the live trace while arguments are composed.

SSE parsing covers fragmented UTF-8, CRLF, multiline frames, final frames without
LF, usage-only events, provider errors/refusals, legacy unsupported calls and
confirmed generation completion. Usage snapshots are cumulative within a request
and added once across requests. Reasoning/cache counts remain subsets. Missing
or interrupted usage is marked incomplete, including attempts failing before a
response; old transcript totals are preserved with honest unknown classification.
Background native input_tokens counts use autoload=false, the actual tokenizer
and chat template, and marginal instruction/tool/skill/template overhead. Explicit
Send can load the requested internal model for exact context-budget decisions.
External/unavailable tokenizers, drafts and skill bodies remain labelled estimates.
Directory listing includes folders without recursively scanning the home directory
by default, so desktop/project paths can be discovered with read tools.

Verified: 98 frontend tests, TypeScript/production build, 147 macOS and 143 Linux
Rust tests, and all-target Clippy on both. Browser checks at 980/1440px cover full
Markdown/reasoning, native text selection, model grouping/add/edit/remove, stopped
runner external inference, per-chat isolation, stale native flags, rename/delete
cancel/confirm/reload, deletion races and layout; Linux/Windows browser geometry
was simulated. The native CA test uses an isolated child CA environment and proves
trusted certificates succeed while wrong hostnames/untrusted roots fail, without
installing a certificate in OS trust stores.

A real isolated Linux run used the same Qwen3.8 abliterator GGUF and pinned runtime:
read_file -> write_file -> final response, three model requests, 4,478 reported
input tokens and 203 output tokens. The native tokenizer then counted 1,655 tokens
for the next request, with 1,344 tokens of empty-turn agent/template overhead.
The isolated runtime was cleaned up; no normal app, model files, services,
settings or SSH tunnels were changed. No release was created. Pulling source
requires npm ci for the Markdown dependencies and restarting the recompiled
native desktop process, including quitting any copy left in the system tray.

## Shared disclosures and agent permissions, 29 October 2026

All expandable sections use one Disclosure component, including download memory
calculations, reasoning, tool output and connection instructions. It provides
SVG chevrons, consistent padding, animated height/opacity/rotation, keyboard
activation, inert closed content and reduced-motion support. Captured scrollbars
observe the animated clipping regions and remove tracks when content closes.
Back/Forward navigation uses SVG icons instead of platform-dependent text glyphs.

File, terminal and web tools are always available, including without a project.
Legacy saved opt-outs normalize to enabled. Ask mode permits OS-wide reads and
project writes, confirms external/no-project changes and each web tool call,
and permits automatic project commands only with native write/network
confinement. Full access skips app approvals. Canonical file destinations are
shown and rechecked after approval; skill resources keep their separate scope.

Native command confinement uses macOS Seatbelt and Linux Landlock ABI >= 3 plus
seccomp. Linux needs no Bubblewrap installation, user namespaces or administrative
setup. The initial Bubblewrap approach was removed because it required
namespace access that AppArmor can restrict. If confinement is unavailable
(including the current Windows implementation), Ask-mode commands require
approval; there is no automatic unrestricted retry. Linux filesystem metadata
operations that Landlock cannot scope are denied in the sandbox and need an
explicit broader command request. Full access keeps OS permissions and existing
bounded tool/output/concurrent-edit safeguards.

Verified: 89 frontend tests, TypeScript/production build, 127 macOS and 123 Linux
Rust tests, and all-target Clippy on both. Native sandbox tests were required
with REQUIRE_PROJECT_SANDBOX=1, so unavailable sandboxes could not silently skip
checks. Real commands cover project writes/global reads, external/symlink and
hardlink escapes, internet/loopback/Unix sockets, host process signals, metadata
changes and quoted project names; Linux also rejects process-group detachment.
Backend regressions cover no-project reads, scoped writes, approved/denied
external writes, repeated web approvals, Full access, legacy migration,
cancellation and changed symlink targets. Windows native execution was not run.
Deliberately detached macOS descendants remain constrained by inherited Seatbelt,
although process-group cleanup does not provide a universal process supervisor.

Browser fixtures exercise actual Discover/Connect/Agent screens at 980px, smooth
intermediate expansion heights, arrow rotation, keyboard controls, hidden tab
stops, streamed reasoning, reduced motion, scrollbar clipping, always-available
search configuration, removal of capability switches and saved permission mode.
The normal Linux app, services, models and tunnels were not changed. A recompiled
desktop-process restart is required. No release was created.

## Per-chat system prompt, 29 October 2026

Tools & instructions now includes a saved system prompt for the current chat.
A nonblank value replaces default assistant instructions from the next request;
blank restores the default. Operational tool permissions/project context remain
configured by the app. No model/API profile behavior is changed.

The prompt persists in the session, defaults to empty in legacy sessions, is
limited to 64 KiB UTF-8, and contributes to the existing instruction/context
estimate. Active turns cannot change their configuration. Save requires the
native response to acknowledge the field, so an older process cannot silently
ignore it. Draft edits can be cancelled.

Verified: 88 frontend tests, TypeScript/production build, 118 macOS and 113 Linux
Rust tests and Clippy. The new backend test covers request contents, persistence
across manager reloads, per-chat isolation, reset/default, size validation and
actual prompt cost. Actual App browser fixture checks save, close/reopen, cancel
and clear at 980px. Normal user app/settings/services remain untouched; a native
rebuild/restart is required for this new configuration field.

## Native scrollbar continuation and unclipped approval labels, 29 October 2026

DOM pointer capture alone did not cover leaving the native WebView. During an
actual mouse drag, the desktop now samples native coordinates and primary-button
state (GDK on the GTK UI thread, Quartz on macOS, Win32 on Windows). Lost DOM
capture/cancel no longer ends a native-backed drag; a native button release does.
One IPC request is outstanding at a time and sampling stops on release, cancel,
unmount or native unavailability. Physical coordinates account for WebView DPI.
The pointer stays an arrow. No global input hook or input injection is installed.

Removed shallow 8-bit-alpha gradients from surface, bubble, runner and button
backgrounds, retaining uniform translucent fills, blur and soft shadows. Approval
labels reserve their intrinsic width, and the 12px arrow's flex basis matches its
width. The model label can shrink when the composer has less available space.

Verified: 88 frontend tests, TypeScript/production build, 117 macOS and 112 Linux
Rust tests, Clippy on both platforms. Browser fixtures verify native IPC samples
continue moving the scrollbar after DOM capture/cancel and stop on native release;
these native samples are mocked. Both approval labels remain completely visible
at 980 and 1440px. GTK code compiles and tests in isolated Linux staging. Physical
mouse movement outside the native Linux window and native Windows execution were
not exercised; a recompiled native-process restart is required for the new command.

## Window surface, captured scrolling and coherent controls, 29 October 2026

The app uses shared neutral surface, border, radius, shadow and motion tokens
across cards, controls, menus, dialogs and chat. The header status tag is the
runner action: hover/focus reveals Start/Stop, while transitions remain disabled.
Approval has no tooltip and matches the model trigger. Model rows with declared
reasoning support open a replacement reasoning menu with back/keyboard controls.
Model, reasoning and approval menus size to content with the trigger as their
minimum width, constrained to the viewport.

DesktopSurface adds a focused/unfocused frame and removes its radius and border
when maximized/fullscreen. macOS/Windows keep native shadows; the Linux frameless
window uses a transparent 12px perimeter with a CSS exterior shadow and native
resize regions. Linux outer minimum size preserves the previous interior size.
Native configuration changes require restarting a recompiled desktop process.

Captured scrollbars preserve real element scrolling, wheel, touch and keyboard
behavior while holding pointer capture during thumb drags outside the viewport.
Discovery is incremental and streaming text updates only remeasure known hosts.
Background tracks are suppressed under dialogs and overlapping floating controls;
menu-owned tracks remain part of their menu for outside-click handling.

Verified: TypeScript, 85 frontend tests and production build; 117 macOS and
112 isolated Linux Rust tests, all-target Clippy on both and Rustfmt. Browser
checks cover outside-viewport drag/return/release, horizontal scrolling, streaming
text and textarea updates, modal/menu layering, no-tooltip approval, nested model
menus, full-access persistence, runner hover/click/transitions, maximize/restore,
and all pages at a 980px Linux interior. Download radio selection preserves
keyboard behavior and has forced-colors and reduced-motion fallbacks.

Browser OS controls are explicitly mocked. Physical Windows window-manager
appearance and pointer capture in the Linux compositor were not exercised.
The normal Linux application, user settings, models, services and tunnels were
not changed. No release was created.

## Explicit LAN, VPN and internet routes, 29 October 2026

Connect now offers this computer, LAN, VPN, internet and SSH directly. LAN uses
an optional HTTP gateway (default 8083) with the installation API key and no
certificate setup. VPN and internet share one HTTPS listener and one security
procedure. The network key is common to both gateways; rotation updates both.
The advanced dialog saves local API, LAN and HTTPS port edits atomically.

The LAN gateway binds an automatically selected private IPv4 interface rather
than all interfaces, rejects non-private source addresses, browser origins and
administrative routes, and starts/stops with the runner. HTTP transport is
explicitly described as unencrypted and intended for a trusted LAN.

Verified: 82 frontend tests and production build; 117 macOS and 112 isolated Linux
Rust tests; all-target Clippy on both and Rustfmt. A live HTTP integration test
checks authentication, inference streaming, blocked administrative/browser
requests, key rotation, disable/re-enable and runner shutdown. Browser fixtures
check distinct LAN/VPN/internet/SSH paths, a single LAN URL, enabled credentials,
absence of LAN certificate instructions, shared HTTPS steps and a 980px layout.
No personal settings, normal source checkout, services or tunnels were changed.
Native Windows execution was not repeated for this change.

## Compact chat controls and native-version diagnosis, 29 October 2026

The composer now keeps project/tools above the message and model/permissions
below it. Known reasoning levels are nested in the model menu. A context ring
shows an explicitly estimated occupancy with detailed usage on hover. Full-access
confirmation checks the native response before closing. The header centers the
runner status and icon action and includes section back/forward navigation.

Verified: 80 frontend tests, TypeScript and production build; 116 macOS and
111 Linux Rust tests; macOS all-target Clippy and Rustfmt. Actual App browser
fixtures cover persisted full access, rejection by an old native process,
reasoning sub-selection, back/forward navigation, and 1440×900/980×680 layouts.
Connect checks cover LAN HTTPS, current-user SSH defaults, complete commands,
immediate secure toggles and validated atomic saves. Browser fixtures mock IPC.

Linux checks identified a version mismatch between an older native binary
and the updated frontend. That binary lacked both permission-mode and
connection-identity support, and its window retained the old decorations.
The app now reports this mismatch; new non-macOS windows also explicitly disable
native decorations during setup. Tests ran in isolated staging without stopping
the user's GUI or changing its settings, services or tunnels. A native restart
is required for an already-open old window. Native Windows execution was not
repeated in this iteration.

## Chat workspace, desktop frame and centralized Connect, 29 October 2026

The desktop uses an icon rail and a continuous custom topbar. macOS retains
native traffic lights in an overlay; Linux and Windows use explicit window
controls. Chat has right-aligned user bubbles, unboxed assistant responses and
one composer. Model, project and permission changes preserve the same transcript.
Ask mode remains the default; explicit Full access skips prompts only for enabled
tools while retaining scope, overwrite, time/output and cancellation checks.

Connect owns network setup, keys, certificate trust, health and advanced ports.
LAN addresses and desktop usernames are detected, managed certificates cover
discovered private/VPN IPv4 addresses, and SSH instructions are complete commands.
Advanced connection changes validate before a single settings transaction.

Verified:

- 78 frontend tests, TypeScript check and production build.
- 116 macOS Rust tests, all-target Clippy with warnings denied and Rustfmt.
- All five real runtime checks: CPU inference, router/headless profile switching,
  HTTPS/authentication, idle release and an agent turn with the updated prompt.
- 111 Linux Rust tests, all-target Clippy and the actual CPU agent turn in isolated
  staging. Runtime and model hashes were reverified. The initial build refused
  to copy a busy runtime resource, so test-only `TAURI_CONFIG` disabled resource
  copying into the active cache; no user process was stopped or reconfigured.
- Actual App browser fixtures at 1440×900 and 980×680 with long history, sidebar
  toggles, preserved drafts/history across model/project changes, permission
  confirmation, bounded modals and viewport-aware rail tooltips. Manual reading
  position survives resizing; bottom-anchored chats stay at the latest message.
- Connect browser fixtures at 900–1440px, plus actual App integration: detected
  LAN HTTPS despite a configured public hostname, immediate enable/disable,
  complete SSH commands with synchronized ports, invalid-field rejection and
  exactly one combined advanced save. Settings contains no connection duplicates.
- Windows-style window actions and maximize/restore updates through explicit
  mocked native APIs. These browser checks do not exercise a physical OS window
  manager, native traffic-light positioning or client/network reachability.

The normal Linux checkout, settings, services and tunnels were not changed.
Native Windows execution remains unverified in this iteration: the preceding
source CI jobs did not start. Earlier service lifecycle results remain historical.

## Secure connections and integrated agent, 29 October 2026

This iteration removes the plaintext LAN inference listener, uses each model's
maximum declared context as the new default policy, adds the desktop-owned agent
and replaces purple interface accents with neutrals. Existing explicit context
allocations are preserved.

Verified locally on Apple Silicon:

- 66 frontend tests, TypeScript checks and production frontend build.
- 106 Rust library tests; opt-in network/runtime tests are separate. Clippy on all
  targets with warnings denied and formatting checks passed.
- Actual bundled-runtime CPU inference for router/headless control, HTTPS
  trust/authentication/streaming, idle model release and the integrated agent.
- Real public HTTPS page fetch and anonymous Exa general web search using the
  agent network client, including normal DNS validation and TLS verification.
  Protocol fixtures cover MCP JSON/SSE framing, ephemeral session headers,
  query-only payloads, bounded highlights and explicit quota failures.
- Actual TLS checks with self-signed and private-CA custom identities, active
  identity capture across file replacements, expired/missing-issuer rejection,
  advertised hostname validation and ordinary clients requiring their own trust.
- Mock HTTP streaming through the complete agent tool loop, approval before a
  write, matching tool results in the next request, and cancellation before any
  approved effect. Tests cover project/skill path guards, public-address checks,
  bounded shell output, killed descendants and safe shutdown draining.
- Browser fixtures using explicit mocked IPC at 1440, 1100 and 980px, including
  a 680px-high window: feature changes update estimates, new sessions use their
  selected project, and Stop cancels pending approval. The composer stays visible;
  chat and tool drawers scroll independently. Native app-frame Connections checks
  at 1400, 980 and 900px show no horizontal overflow, including long commands.
- Real frontend preview has no console errors. Tooltips/dropdowns stay inside
  the viewport, accent controls are neutral, and generated client code contains
  no credentials or insecure remote URL.

The browser/IPC fixtures do not claim native OS shell or permission dialogs were
exercised there. The native source CI run
did not start and provides no new Windows/Linux test evidence.
A Windows API type-check covers the new command Job Object calls; it is not a
substitute for a native Windows run.

Ubuntu validation was completed in an isolated staging directory:
101 library tests passed, seven opt-in tests skipped, Clippy passed on all targets
with warnings denied, and real public HTTPS/Exa search passed separately. The
actual CPU agent test also passed in the preceding staged check. Runtime
manifest file hashes and the staged smoke model were verified before execution.
The normal Ubuntu checkout, settings, services and tunnels were not changed.
No workstation services, user models, tunnels or existing client configurations
were changed by these tests.

## Optional startup service, 27 October 2026

The desktop now runs inference as the current user without installing a system
service. Only explicitly enabling **Runner before login** installs the native
service. Disabling it removes the integration and restores the previous desktop
startup preferences. Ordinary Stop preserves the installed integration.

Validation of this iteration includes:

- 52 frontend tests, TypeScript checks and a production frontend build.
- 72 macOS Rust tests (four opt-in tests skipped) and Clippy with warnings denied.
- 67 Linux Rust tests (five opt-in tests skipped) and Clippy with warnings denied
  in an isolated staging tree on Linux.
- 130 sandboxed Linux helper scenarios and five macOS helper cleanup scenarios.
- Browser fixtures exercise normal Start/Stop without installation, boot switch
  locking during activity, service error isolation, the combined header controls
  and LAN endpoint spacing.
- Filesystem fixtures verify cleanup of known IPC and installer artifacts while
  retaining model sentinels, unknown files and symlinks. Mode changes are blocked
  in the backend while inference is active, as well as in the interface.

Native Windows validation is recorded in the source CI. It exercises actual SCM
Start/Stop and virtual-account file access, exact ACL rollback, historical model
paths, ownership restoration, operation serialization and profile cleanup.
Earlier permission-only checks did not detect Windows keeping the profile loaded
after Stop, so they are not evidence of complete profile removal. A real started
SCM fixture confirms `DeleteProfileW` can return `ERROR_SHARING_VIOLATION` (32)
after service deletion, no live service-account process and ACL rollback. The
app treats that as committed service removal with explicit pending cleanup,
retaining a retryable journal and returning to desktop mode. It does not force
registry unload or claim that locked profile files have disappeared. Final
native results are recorded below; a physical reboot and the interactive UAC
dialog remain manual validation boundaries.

The native Windows permission/profile job passed in CI.
It verifies three real sharing-violation retries, committed service/ACL removal,
preserved models/settings/data/source and preexisting/later ACL changes, durable
historical path protection, setup marker reset and explicit pending cleanup.
A separate synthetic profile under a fresh private service SID is confirmed
unloaded by Windows, then actually removed through `DeleteProfileW`; the native
service, profile directory, ProfileList entry, ACL journal and operation lock are
confirmed absent. This provides native removal coverage for the released-profile
case without claiming that the hosted worker performed a reboot.

The full Windows source job
also passed: 53 Rust tests (four opt-in tests skipped), the pinned download
resume test, native CPU inference, the release application build and the actual
compiled application's SCM/named-pipe lifecycle. The
macOS source job
passed its complete build, native CPU inference and launchd lifecycle too.
The Linux job passed its Rust/helper suites but its download test correctly
refused to run with only 1.4 GiB free on the hosted machine. The workflow now
removes unused hosted SDKs before building; the downloader's 2 GiB free-space
reserve is unchanged.

## Native-service architecture before the optional-service redesign

The following section records validation of the preceding architecture; its
mandatory installation model has been superseded by the optional mode above.

That runner lifecycle used an installed native service on Linux, macOS and
Windows without a desktop inference fallback. Shared framed commands,
inference supervision and shutdown are exercised by the existing control tests;
native modules own OS registration and peer authentication.

Linux readiness was tested with an installed PolicyKit integration. The previous unprivileged `pkcheck --detail` probe was rejected by
PolicyKit itself, even though permissions worked. The new read-only registration
check reports installed/controllable correctly. Real noninteractive systemctl
Start and Stop and the fixed boot-disable helper succeeded. The final source
also passed
61 Linux Rust tests, with five opt-in cases skipped; the installed-service status
test was run explicitly and passed. Source validation used an isolated staging
tree, retaining the normal source checkout.

Local macOS validation passed 64 Rust tests, 46 frontend tests, the production
frontend build and Clippy with warnings denied. A real temporary per-user launchd
job exercised boot disabled, explicit activation, duplicate activation draining,
Stop, restart and the enabled boot check. Runtime staging tests cover verified
manifest files, source preservation, failed-copy rollback, missing-file repair
and bounded generations. No administrator LaunchDaemon was installed during
these tests. The system installer transaction has syntax and source checks;
its OS authorization dialog, cold boot and FileVault behavior remain manual
validation boundaries.

The native Windows lifecycle test passed in CI
with actual SCM installation, restricted virtual account, scoped service
DACL, authenticated named-pipe reply matching the SCM PID, complete IPC Stop,
SCM Start/Stop, automatic/manual startup configuration and service removal while
retaining source/model sentinels. That Windows job also passed Rust tests, a full
desktop build and CPU inference with the bundled engine. Its account was already
elevated, so this does not test the interactive UAC dialog or a physical GPU.
The macOS job passed its full build, CPU inference and launchd smoke test too.
Later source fixes for macOS runtime repair and Windows first-run configuration
have local unit/type-check coverage; inspect the latest main-branch workflow for
its final native results.

## Current source iteration

Locally verified on macOS arm64, using isolated test settings and the bundled
pinned engine:

- TypeScript check, 31 frontend unit tests and production Vite build.
- Rust unit tests for legacy profile migration, alias uniqueness, INI validation,
  unavailable-folder preservation, concurrent settings saves, download safety,
  pagination cursor validation and process ownership.
- Source-mode settings saves preserve an existing stable login entry; development
  builds reject changes that would register a Vite-dependent debug executable.
- A deliberately slow five-second runner shutdown while snapshots and settings
  remain responsive; process transitions do not hold the UI's state locks.
- Real HTTPS connections: private CA trust required, missing/invalid key returns
  401, administrative routes return 404, multiple model aliases pass through,
  streaming delivers its first chunk before upstream completes, and key rotation
  invalidates the old credential. Status contains no key and reports the identity
  actually served even when a custom PEM file changes on disk.
- Stable local CA across hostname changes and Unix private-file permissions.
- Private Unix control socket permissions, peer identity, single ownership,
  message bounds, allowed command dispatch and headless argument validation.
- Actual native headless executable with DISPLAY/WAYLAND unset: two API aliases
  initially unloaded, real requests load and swap profiles, a 4,096-token profile
  override is observed, same-process settings/scan/snapshot control works,
  explicit Stop terminates the headless process and releases the API port and
  private socket, and repeated Start/Stop uses the same configured runner.
- Real CPU inference through CoreState, context allocation, token usage, metrics,
  origin restriction and owned-process cleanup.
- Live Hugging Face pagination returns 48 repositories on two pages. The pinned
  downloader's existing network test covers resume, SHA and refusal to overwrite.
- Browser visual/interaction QA: locked sections are blurred and inert, navigation
  works during a pending stop, exports include all profiles, context/draft/flash
  settings save, live search rejects stale results, load-more appends results,
  auxiliary downloads remain usable, and compact views have no horizontal overflow
  or JavaScript errors. These are explicit test fixtures, not production fake data.
- Thirty-five sandboxed installer scenarios verify rollback after partial failures,
  previous active/enabled state restoration, foreign-unit rejection and incomplete
  rollback reporting. The harness refuses root and never changes OS services.
- Portalled tooltips remain visible beyond card clipping and flip/shift at window
  edges. Themed selectors pass keyboard, outside-click and modal Escape checks;
  numeric fields preserve decimal input and keyboard stepping.
- Rust formatting and `cargo clippy --all-targets -- -D warnings`.

`npm run test:runtime` runs all three opt-in native inference tests after fetching the
pinned 105 MB smoke model. Reports/screenshots are in ignored `artifacts/`, never
committed or shipped. Tests do not require or modify the existing Linux service.

## LAN, settings and profile iteration — 27 October 2026

Validated using isolated fixtures and local native runtime tests; this iteration
does not change a user's Linux settings, OpenCode configuration, tunnel or trust
store as a side effect of testing.

- Real owned CPU engine with separate LAN HTTP and HTTPS listeners: authenticated
  completion, missing/invalid Bearer rejection, admin-route denial, browser-origin
  denial, key rotation, no key in health/status/snapshot, and shutdown cleanup.
- Local self-check verifies TLS chain and the actual advertised certificate name,
  authentication and upstream catalog/health. Its external reachability field is
  explicitly not tested; router/public access is a separate client-side check.
- GGUF fixtures cover actual sampling defaults and template capability hints;
  missing values remain unknown. Startup policy tests separate app login from
  start-with-app and preserve source-mode native startup registration.
- Actual Unix IPC regressions reject settings writes between incompatible old
  and new builds in both directions, preserve enabled LAN settings on disk and
  in memory, and still accept a complete current-build settings save.
- Bounded header inspection: three local HTTP Range cases, rejection of full
  HTTP200 before reading its body, and a separate real pinned Hugging Face file.
- Memory tests include architecture-dependent f16 KV arithmetic, context scaling,
  missing metadata, Qwen hybrid layer masks and MTP exclusion, f32 recurrent state, unified memory, placement and current headroom. Template tests reject unsupported evidence sources and cover explicit effort domains/defaults and tool hints; generated configurations preserve per-profile overrides and Pi level nulls. A separate opt-in check reads an actual bounded Qwen3.8 GGUF prefix.
- Browser fixtures verify sticky save; Save/Discard/X navigation and failure
  handling; late-edit preservation; immediate draft-dependent locks; health
  checks and stale-result suppression; profile creation from either table;
  guided context/sampling and the single read-only Model default mode;
  exact field/ID clipboard contents in client setup;
  desktop and 500px layouts without overflow or JavaScript errors.
- Startup fixtures verify immediate boot configuration without implicit Start/Stop,
  all four dependent options on and locked while boot startup is enabled, preserved
  unrelated drafts, service-authorization failure recovery, and usable Start/Stop
  controls after a stopped daemon leaves stale diagnostic service mode.

Source builds, public certificate copies, diagnostic notes and screenshots remain ignored under `artifacts/`.

## Unified runner lifecycle — 27 October 2026

- The real headless executable replies to Stop, terminates successfully, and
  releases its engine, API port, control socket and ownership lock. A new process
  starts and infers with the unchanged saved settings. Repeated Start is idempotent.
- Start/Stop and boot enable/disable are independent operations. The sandboxed
  installer matrix covers active/inactive and enabled/disabled states, fixed-unit
  ownership, bounded systemd failures and complete/incomplete rollback.
- Boot startup defaults off. Enabling it persists all four dependent startup
  values; disabling it permits normal editing without starting inference.
- Desktop-owned download jobs and file state survive inference Stop and remain
  visible alongside service-owned runner telemetry.
- Browser fixtures cover immediate boot changes with dirty drafts, forced/locked
  startup switches, startup-registration guards, partial failure reconciliation,
  stopped-service restart and compact layouts. No real user's OS startup or
  service configuration was modified for these tests.
- Tray unit tests verify transition labels/disabled actions, active-error Stop
  availability, badge colors and preservation/restoration of the original icon.
  The real headless test verifies its lightweight ready/active status. Native tray
  rendering/menu behavior still needs desktop-environment testing on each OS.

## Platform and deployment limits

The service-removal and persistent-download extension passes 43 frontend tests,
55 Rust tests on macOS and 59 on Linux (four opt-in tests skipped on each).
Clippy with warnings denied passes on both native platforms. Installer removal
checks include 128 sandbox scenarios plus nine focused checks of the minimal
remove command; no administrator access or real service changes were used.
Removal tests cover active/runtime-enabled rollback, absent old runtime paths,
fixed-user scope and postcommit settings preservation. Browser checks cover the
red Danger zone, confirmation/cancellation/error/retry, postcommit warnings, and
the floating settings bar with unchanged layout/anchor while scrolling and Cancel.

Queue tests cover stable IDs, real partial-byte recovery, interrupted states,
unchanged and replaced completed files, final-promotion crash recovery via local
SHA verification, corrupt/oversized/symlink/FIFO journals, pending hydration and
acknowledged pause/close admission. The pinned 1.2 MB Hugging Face test actually
pauses, reloads the journal, resumes the same ID, verifies SHA, refuses duplicates
and downloads again after deletion. Browser checks retain the same DOM card
through three pause/resume cycles and a simulated reopen; hydration/error states
block only download actions. Desktop-native quit confirmation and real OS
install/uninstall approval remain manual desktop checks.

The preceding service-setup changes passed the full
CI run on Linux x64, Windows x64 and macOS arm64. That run predates the removal and
download extension above; it is not evidence of a completed CI run for that extension.

The explicit service-setup iteration was checked with 43 frontend tests, 46 Rust
tests on macOS and 50 Rust tests on Linux (four opt-in tests skipped on each),
plus 77 sandboxed installer/helper scenario executions. The sandbox executes the
generated PolicyKit rule against owner/foreign-user, other-unit and unsupported
verb/action cases; verifies default denial, repeated setup, migration, partial
failure rollback, boot toggles preserving runtime/file state, and recreation of
the private lock directory after a simulated reboot. Command tests verify that
runtime controls cannot prompt or invoke an installer and that permission probes
include the same scoped details as the installed rules.

Browser fixtures verify the actual app's setup/checking/error screens, cancelled
and retried installation, pending-state locks, integrated-platform bypass, no
implicit Start or boot enablement, and narrow layouts. Linux Rust checks use a
separate staging tree; no service was installed or OS startup changed during this
iteration. Live PolicyKit approval and a complete install/reboot cycle still need
testing through the app on a real desktop.

The systemd installer has shell syntax checks and is compiled only on Linux;
macOS headless tests do not establish that Linux installation, polkit prompts,
boot ordering or router forwarding work. The CI matrix compiles and
tests source on Linux x64, Windows x64 and macOS arm64. A configured workflow is
not evidence that a particular run passed; inspect the run for its actual result.

Public reachability must be tested from outside the LAN after router/firewall
configuration. No such result is implied by the local TLS test. GPU profile
performance on Linux also requires testing on the target hardware.

No new release is created for this source iteration. The historical native CI
run predates these changes. Earlier 0.1.2 macOS packaging/signature and
bundled-resource checks do not validate a new source checkout's packaged release.

Signed/notarized distribution and a completely offline source rebuild remain
unverified; see [offline operation](OFFLINE.md).

Model deletion regressions cover stale fingerprints, rollback on settings-save failure, complete split-shard removal, primary/draft profile cleanup and unknown IDs. Catalog tests distinguish receipt matches, imported name/size matches, destination conflicts and files removed after scanning. The opt-in pinned download test now exercises a real verified download, duplicate refusal, deletion and successful re-download while retaining the old scan data. Browser fixtures cover confirmation/cancel, pending-operation controls, row tags, blocked download buttons and availability after deletion.

## Chat defaults and empty state, 29 October 2026

- New chats store the actual default system prompt, visible in Tools. Explicitly
  clearing it omits the system role and hidden operational instructions. Native
  permissions still apply; optional skill discovery and retained context remain
  ordinary user-role context. A versioned migration preserves legacy implicit
  defaults without restoring deliberately cleared prompts after reopening.
- The model picker displays the selected effort, or the known profile/model
  default, beside its name with reduced opacity. Unknown levels remain absent.
- Empty chats display the monochrome app mark and the conversation-start caption;
  the old heading, description and suggestion buttons are removed.
- Browser checks at 980 and 1440 px cover empty-state geometry, visible defaults,
  clearing/reopening, explicit/default reasoning and absence of browser errors.
  The existing prompt save/reopen/cancel check also passes.
- TypeScript, production build, 98 frontend tests and native Clippy pass. Native
  prompt tests cover default visibility, persistence, legacy migration, zero core
  prompt cost, omitted system role, and preservation of tools/skills/context.

## Permission descriptions and reasoning reset, 29 October 2026

- Permission options have concise descriptions inside the menu, while the
  selected button retains its compact label. Browser checks verify both exact
  descriptions and viewport fit at 980/1440 px.
- The empty-chat caption and logo share one opacity/color layer, ignore pointer
  input and cannot be selected as text.
- Reasoning badges and saved chat configuration accept only levels declared by
  the selected model. Switching to a model without a reasoning selector clears
  the stored override and hides the badge. Previously selection already cleared
  the override, but a model/profile default could still be displayed without a
  declared selectable level. Existing native send validation also rejects
  unsupported overrides before inference.
- Production build, 100 frontend tests, empty-state/prompt/picker checks and the
  existing chat integration suite pass at 980/1440 px. The latter covers external
  models, stopped-runner chat, per-chat selections, Markdown and deletion.

## Compact conversation turns, 29 October 2026

- Work flows combine commentary, expandable Markdown reasoning and one row per
  tool call/result. Summaries show commands/paths/queries. Nonzero shell exit
  codes and tool errors are shown as failures rather than successful actions.
- Native turn timing/outcome metadata persists across reopening and is excluded
  from the model wire format. Recovery preserves cancelled/error outcomes and
  marks unfinished turns interrupted without fabricating completion durations.
- Browser checks at 980/1440 px cover live timing, tool details, reasoning,
  successful transition to a closed `Worked for …`, final answer visibility,
  reopening the work log, and absence of duplicated tool rows. Screenshots were
  inspected in active, completed and expanded states. Existing chat/provider
  regression checks also pass, including triple-click selection and Markdown.
- Production build, 106 frontend tests, 149 native tests (8 explicitly ignored)
  and native Clippy pass. Tests cover grouping, final-message detection, partial
  errors/cancellation, permanently visible approvals, duration persistence and
  exclusion of timing fields from inference requests.


## Passive selection, model status and syntax, 29 October 2026

- Production `agent_estimate` is now a filesystem/session-only estimate, with no
  runtime URL or model request. The diagnostic exact-count function is test-only.
  This removes the passive sleeping-model wake path caused by the pinned runtime's
  `create_response()` token-count handler. Explicit Send retains exact token/context
  budgeting and normal inference autoload; idle/sleep preset values are unchanged.
- Runner status uses catalog loading/loaded/sleeping states and exact matching
  router stop events for unloading; old events cannot override a newer spawn.
  Long names truncate within the header control, and Stop remains usable during
  model loading/unloading.
- Reasoning summaries contain their text on one ellipsized line. Expanding a
  work log places its content below the existing divider, above the final answer,
  with no second divider. Syntax colors use rehype-highlight's common language
  grammars and a GitHub-dark palette; unrecognized/unlabelled code remains plain.
  HTML stays escaped and copied code retains its original text.
- Browser checks at 980/1440 px pass for lifecycle labels, long model names,
  reasoning truncation, one-divider layout, TypeScript/Python colors and exact
  clipboard text. Work-flow and existing chat/provider regression checks pass.
  Production build, 108 frontend tests, 150 native tests (8 ignored) and Clippy pass.
- Source audit confirms no enforced memory ceiling/reservation; no stress test or
  changes to user memory/context settings were performed.

## Linux tray GTK diagnostic, 29 October 2026

- The Linux tray diagnostic reproduced the intermittent
  `gtk_widget_get_scale_factor: assertion 'GTK_IS_WIDGET (widget)' failed`
  message independently of the app.
- Two minimal C probes reproduced the warning without Llama Deck, WebKit or an
  inference process. A plain `GtkStatusIcon` reproduces it. An AppIndicator probe
  runs normally with the desktop's StatusNotifierWatcher available; the same
  probe on a private `dbus-run-session` bus without that watcher reproduces it.
  GDB with `G_DEBUG=fatal-criticals` applied only to the disposable child traced
  the warning through GTK and libayatana-appindicator. No user application,
  service, setting or display backend was changed.
- [GTK's legacy status icon implementation](https://github.com/GNOME/gtk/blob/3.24.41/gtk/deprecated/gtkstatusicon.c#L1334-L1343)
  reads the widget's scale factor before checking for a null widget.
  [Ayatana's fallback](https://github.com/AyatanaIndicators/libayatana-appindicator/blob/0.5.93/src/app-indicator.c#L1371-L1479)
  creates that legacy icon when the notification watcher is unavailable or slow.
  This concerns tray scale/visibility on Wayland; it does not indicate an
  inference failure. Application-level warning suppression and speculative
  display-backend changes were deliberately avoided.
- Probe sources and GDB logs remain outside the repository.

## Context usage, defaults, timestamps and memory protection, 29 October 2026

- The ring uses the latest completed, reported request's input plus completion,
  divided by its selected context allocation. Cached input and reasoning are
  subsets and are not added twice. Cumulative session spend and approximate
  draft counts no longer drive the arc. Missing/stale usage remains neutral;
  model changes and compaction invalidate old occupancy without changing its
  historical accounting provenance. The tooltip contains percentage, tokens /
  capacity and automatic-compaction status only.
- Inference and compaction share the same reply reserve and input budget. The
  existing exact-token compaction test verifies complete old turns are compacted
  before a request exceeds that budget, with the full saved transcript retained.
  Passive estimates read settings/GGUF headers without contacting model endpoints.
- New settings default to 32,768 context tokens and new profiles inherit App
  default, capped at a smaller declared model limit. Model limit remains the
  explicit zero-value policy on both selectors. Existing explicit allocations
  are preserved; duplicate numeric model-limit choices were removed.
- New messages persist creation timestamps, excluded from inference requests.
  Hover/focus displays localized date/time beside Copy. Legacy messages remain
  undated unless a real user-turn timestamp exists.
- Memory protection samples the owned router/model tree every 250 ms against
  configurable RAM headroom and a runner budget. Tests use isolated sleeping
  process groups with test-only thresholds, not memory exhaustion. They verify
  termination, latched recovery, unrelated-process exclusion and cleanup of
  model descendants before reaping a router. Service retries stay off after a
  safety stop. A failed termination keeps controls active until stop is confirmed.
  Windows owns its descendants through a kill-on-close Job Object; this change
  was reviewed at API/source level but not executed natively on Windows.
- The stop reason recommends a smaller model, reduced context or changing RAM
  protection in Settings. A single notification and persistent global notice
  expose the reason and settings action. Browser checks at 980/1440 px verify
  notification deduplication across polling, restart/new-stop behavior, enabled
  memory settings, unsaved-draft navigation protection, reduced-motion focus,
  Agent transcript scrolling and an unobstructed composer.
- macOS available-memory sampling uses Mach free/inactive counters to avoid the
  bundled sysinfo version's false zero on compressed-memory hosts. Linux DRM
  emergency VRAM checks apply only to devices opened by the owned tree and with
  available counters. Protection remains sampled, can overshoot briefly and is
  not an OS allocation cap or physical memory reservation.
- Final checks: 115 frontend tests, TypeScript and production build pass;
  macOS 159 native tests pass (8 explicitly ignored), Linux 155 pass (9 ignored).
  Clippy with warnings denied passes on both hosts. Linux verification ran in a
  separate cache checkout; user source, installed services and settings were
  unchanged. Context, timestamps, memory settings and safety notices were also
  visually inspected at 980/1440 px.

## Separate VRAM/RAM safeguards and Linux thread regression, 29 October 2026

- Diagnosed the reported 140,930 MiB false RAM stop: sysinfo 0.33 inserts Linux
  userland task/thread entries with the owner's parent and the same memory map.
  Summing those entries multiplied process RSS by its thread count. Independent
  read-only tests confirmed this overcount in the desktop app. A disposable Python
  process with a 16 MiB buffer and eight workers had 28,228 KiB real RSS versus
  253,836 KiB when its nine task entries were summed. No model was loaded for
  either diagnostic.
- Process tracking now excludes thread entries before child discovery, fixing
  both RAM usage and the mistaken classification of idle router threads as model
  children. Linux owned-process PSS avoids double-counting shared resident pages;
  macOS reads physical footprint through proc_pid_rusage without elevation.
  Missing readings fall back to per-process RSS. Tests exercise a real Linux
  thread, PSS parsing, same-user macOS footprint, ownership and the existing
  protective stop/orphan cleanup paths.
- RAM reserve and runner RAM limit remain independent protections. Dedicated
  VRAM now has configurable reserve and adapter-wide usage limit, including other
  applications on adapters used by the runner. Automatic reserve is 1 GiB capped
  at a quarter for small devices; the limit is capacity minus reserve. An invalid
  reserve shows a clear configuration reason. Explicit reserve updates native
  fit-target; explicit context/layer allocations remain unchanged.
- A shared telemetry module classifies dedicated, unified or unknown memory.
  Apple's Metal hasUnifiedMemory identifies the actual shared capability; the
  native Metal probe reported unified memory. AMD's Linux Fusion capability
  distinguishes APUs from dedicated cards. The Vulkan probe reported dedicated
  capacity and current use. Global
  counters are validated; repeated DRM descriptors cannot multiply usage.
- Windows uses D3D12 UMA capability, DXGI physical dedicated capacity and global
  WDDM performance counters. PID identities associate owned processes with
  adapters; per-process counters are not summed into global usage. DXGI process
  budgets and Metal recommended working-set budgets are not represented as
  physical VRAM totals. Windows module cross-compilation and Clippy pass, but
  native Windows hardware execution remains untested. Unsupported Linux drivers
  stay unknown rather than guessing topology or capacity.
- Home and Settings use detected topology, independently of the OS string. Home
  shows a single shared-memory capacity for UMA, separate GPU/system bars for
  dedicated memory, and no fabricated VRAM for unknown/CPU-only configurations.
  Settings show the applicable RAM/VRAM controls, with GPU-wide usage explained.
  The persistent stop reason appears only on Home. Error toasts continue on all
  pages, with the existing latch-based deduplication.
- Browser checks at 980/1440 px verify dedicated and unified memory values/bars,
  saving all four RAM/VRAM settings without installation/admin calls, Home-only
  persistent notice, toast visibility in Agent, settings shortcut focus, no
  horizontal overflow and no browser errors. Screenshots were visually inspected.
- Final frontend checks: 123 tests pass, TypeScript and production build pass.
  Native macOS: 164 pass / 8 ignored; Linux: 162 pass / 9 ignored; all-target
  Clippy with warnings denied passes on both. The first maximally parallel Mac
  run hit the existing three-second slow-shutdown fixture timing limit; its
  isolated rerun and a complete four-thread run passed. Linux checks ran only in
  an isolated cache checkout. No normal Linux source, settings, services, actual
  inference models or memory-stress loads were changed/started.

Primary references: [sysinfo Linux task enumeration](https://github.com/GuillaumeGomez/sysinfo/blob/v0.33.1/src/unix/linux/process.rs),
[Linux PSS accounting](https://docs.kernel.org/filesystems/proc.html),
[AMD physical VRAM counters](https://docs.kernel.org/gpu/amdgpu/driver-misc.html#gpu-memory-usage-information),
[Metal unified-memory capability](https://developer.apple.com/documentation/metal/mtldevice/hasunifiedmemory),
[Windows UMA capability](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_feature_data_architecture),
[Windows global versus per-process GPU memory](https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/).

## Available GPU sensors and Home metric placement, 29 October 2026

- Power draw was always unavailable because the core snapshot hardcoded
  `powerWatts: null`; the sampler had no power field. Linux now reads the selected
  GPU's actual hwmon average power, falling back to instantaneous power, and
  propagates watts through the shared sample, monitor and public snapshot.
  The test covers microwatt conversion, precedence/fallback, genuine zero,
  missing/invalid sensors and rejection of a configured cap as consumption.
- Read-only Linux checks distinguished measured average power from the power
  cap. An isolated native sampler reported utilization, temperature and power.
  No model, stress load, service or user configuration was started/changed.
- macOS powermetrics explicitly rejected a non-elevated GPU-power request. The
  app does not install a privileged telemetry helper or use private APIs. The
  existing macOS/Windows providers leave unsupported sensors unknown, and Home
  omits those fields rather than displaying unavailable placeholders.
- GPU/CPU utilization appear only in the upper cards. GPU VRAM and RAM appear
  only under System resources; detected shared memory uses one Unified memory
  bar. The upper grid reflows to three cards when GPU utilization is unavailable.
  GPU utilization and sensor zeroes remain legitimate displayed readings.
- Browser checks at 980/1440 px verify values and placement without duplicates,
  dedicated and unified memory layouts, optional sensor visibility, genuine
  zero values, no horizontal overflow and no browser errors. Screenshots of the
  measured-sensor and unavailable-Mac-sensor states were visually inspected.
- Production build and 123 frontend tests pass. Native macOS: 164 pass / 8 ignored;
  isolated Linux: 163 pass / 9 ignored; all-target Clippy passes on both. The shared
  GPU module and its Windows constructors cross-compile successfully; Windows
  sensor hardware was not tested.

## Chat streaming motion and tooltips

- Production build and 130 frontend tests pass, including appended-text identity,
  bounded streaming spans, Markdown safety/copy text and empty tooltip guards.
- Browser checks at 980/1440 px verify append-only fades, collapsed/expanded
  reasoning titles, shared heading/chevron shine, reduced motion, completion,
  one disabled Add project tooltip and no enabled Delete chat tooltip. No
  horizontal overflow or browser errors; the chat screenshot was inspected.
- No native runtime or service changes.

## Optional power access and chat readiness, 30 October 2026

- Build, 130 frontend tests, 165 native macOS tests (8 ignored), and native
  Clippy pass. GPU power parsing checks explicit units, zero, nonfinite/negative
  rejection and separation from CPU readings. Readings older than 30 seconds
  are ignored; the sampler atomically replaces a bounded snapshot.
- Browser checks at 980/1440 px cover unavailable values, the authorization
  dialog, cancellation/retry, readings after enabling, removal, and top-right
  toast placement. The settled dialog screenshot was visually inspected.
- Browser chat checks cover disabled Send/Enter during startup and shutdown,
  enabling only on readiness, and toast-only runtime errors. Existing external
  provider chat regressions also pass at 980/1440 px and with no local profiles.
- The privileged launchd installation/removal was not executed on the host;
  UI flows used a simulated native authorization result. This change does not
  install the helper until the user explicitly unlocks readings in the app.
  Linux/Windows continue using their existing unprivileged sensor providers;
  unsupported readings remain a dash rather than implying elevation helps.
- Sampling uses macOS powermetrics' GPU power estimate. See the system
  powermetrics manual/help and [Fleet's root-required SoC power sampler](https://fleetdm.com/tables/macos_soc_power).

## Home hardware names, 30 October 2026

- CPU/GPU descriptions sit above their full-width utilization bars with a 9 px
  gap and wrap inside the card. Browser checks at 980/1440 px verify spacing,
  long GPU labels, no overflow and no browser errors; screenshot inspected.
- Linux names prefer driver product_name, then the exact device's udev PCI model
  (including board identity), then the local pci.ids database. Missing names
  use actual PCI IDs rather than a misleading DRM card index.
- The new standalone resolver compiled and identified a GPU and its board
  in an isolated Linux test. No services, settings or source files changed.
- Three native naming tests cover lookup precedence, PCI vendor/device parsing,
  exclusion of subsystem/class entries and honest unknown-device fallback.
  Production build, 130 frontend tests and macOS Clippy pass.

## Anchored important notices and cursors, 30 October 2026

- Runner errors share an absolute notice layer outside page scrolling. Its
  actual height (including wrapping or multiple notices) sets the toast origin
  through ResizeObserver; the page layout does not gain a notification row.
- Dismissal reaches the desktop runner or authenticated service owner. It
  compares the expected error, refuses stale acknowledgements, clears the
  displayed error and retains memory protection's automatic-restart latch.
  Repeated sampling cannot restore the acknowledged failure; a new start resets
  acknowledgement, and a different failure remains visible. Logs are retained.
- 130 frontend tests, 169 native macOS tests (8 ignored), build and Clippy pass.
  Native tests cover acknowledgement and private service dispatch, including
  stale-error rejection and remaining stopped. The existing real owned-process
  safety-stop test also confirms acknowledgement preserves the watchdog latch
  and does not restore the cleared error during subsequent sampling.
- Browser tests cover scroll/navigation anchoring, vertically centered icon/X
  after wrapping, live toast offsets, failed dismissal/retry, removal across
  polling, default control cursors and preserved Linux resize-edge cursors.
  These checks supersede the earlier Home-only persistent-notice behavior.

## First Agent entry after startup, 30 October 2026

- The supplied macOS startup log identifies the reset: Vite's default HTML scan
  included local QA pages and src-tauri/target generated pages. A QA page
  imported missing node_modules/.vite/deps files after npm ci, aborting the scan.
  The log then shows two full reloads, including discovery of event/Markdown
  dependencies when entering Agent.
- optimizeDeps.entries now selects only index.html. The late-loaded event and
  Markdown dependencies are explicitly included in optimization. The chat keeps
  its lazy production bundle; no route persistence workaround is introduced.
- WebKit and Chromium each pass two fresh browser sessions on an isolated dev
  server/cache with simulated native APIs and StrictMode: first Agent entry,
  no document reload or Home reset, preserved draft, and Back navigation.
  Deliberately broken QA/generated HTML files in that isolated tree do not
  interfere with the application scan. Browser errors and full-reload events
  are checked. These are browser checks, not a replay inside the user's Tauri
  process.
- npm lifecycle approvals are pinned to esbuild@0.28.2 and fsevents@2.3.3. An
  isolated npm ci succeeds without skipped-script warnings and reports zero
  vulnerabilities. Runtime binaries, user settings, services and tunnels are
  unchanged.
- Production build and 130 frontend tests pass. A pre-existing memory-settings
  test was updated to assert the RAM/VRAM controls rather than wording that
  the user had explicitly requested removing.

## Work indicators and motion review, 30 October 2026

- The stopped runner retains its hover/focus styling without rolling an identical
  Start runner label. Different status/action labels keep the existing roll.
  Chat stop/play SVGs use solid current-color fills; navigation icons retain
  their stroke treatment.
- Reasoning and tool events identify the current work row. Only that row shines;
  pending siblings and completed tools do not. Approval pauses shine; resuming
  work clears the stale Waiting for approval label. Concise native approval
  descriptions include external-file wording for writes/edits. Permission
  requirements and tool execution remain unchanged.
- New motion inventory: notifications, important notices and approvals fade in
  and out (180 ms) with 5 px vertical travel (220 ms) and measured-height changes
  (240 ms). The toast origin follows the important-notice layer. Chat sidebar
  width/padding changes take 220 ms and opacity 160 ms. Page changes fade 180 ms.
  New user messages, work headings/rows, chat-list entries, Discover results,
  downloads, activity, slots, empty states, profile-catalog rows and file options
  fade with 4 px travel over 180 ms. Model/profile table rows, inline form notices
  and connection-health results fade over 180 ms. Mini progress/utilization bars
  interpolate width over 240 ms; status badge colors/borders over 180 ms.
- Production build, 132 frontend tests and native macOS tests (169 pass / 8
  ignored) pass; all-target Clippy passes. Existing transcript tests were kept
  and extended for current-row shine and approval/completion pausing. Native
  approval tests require explanatory text and external-file wording.
- Chromium and WebKit at 980/1440 px verify stopped/running hover behavior, solid
  stop fill, reasoning-to-response-to-tool shine, approval waiting/resuming,
  notification enter/exit, measured important-notice offset and dismissal,
  sidebar collapse/restore, reduced motion, no overflow or browser errors.
  WebKit screenshot inspected. Existing chat/external-provider and streamed-text
  regressions pass, including draft/session actions and append-only fades.
- No release, service/configuration changes or model operations are performed.

## Directional page transitions, 30 October 2026

- Sections enter with an 8 px vertical movement and fade over 220 ms, upward
  toward lower rail destinations and downward toward higher ones. Settings is
  last in the order. Back/Forward follows destination position, not history
  direction. Initial entry keeps its fade; selecting the current page does not
  restart motion. Unsaved-settings prompts animate only after navigation commits.
- Relative offsets preserve viewport anchoring for fixed controls/dialogs.
  Captured scrollbars remeasure during page movement and once it ends/cancels.
  Reduced motion disables the page transition.
- Production build passes. Chromium and WebKit at 980/1440 px pass directional
  keyframe checks, history, same-page selection, settings discard navigation,
  fixed save-bar/dialog positioning, final scrollbar alignment, reduced motion,
  no horizontal overflow and no browser errors. No release or system changes.

## Empty-chat composer and visible failures, 30 October 2026

- The composer is available with no selected/saved chat. New chat opens an
  unsaved draft; model/reasoning, project, permission mode and tools/instructions
  stay configurable before sending. Native defaults come from `agent_draft`.
  The first send creates and selects exactly one sidebar entry. Failures retain
  text and retries reuse that entry. Switching to New chat preserves the older
  chat's unsent text; pending drafts survive in-app page navigation.
- Run errors/interruption reasons render in the conversation outside collapsible
  work, with the app's existing fade/slide entry treatment. Per-turn reasons are
  saved and survive follow-ups/reopening. Older session errors migrate onto the
  relevant turn. Rejected sends are persisted separately without inserting an
  unsent user message, cleared on accepted send, and never overwrite an active
  run's outcome. UI-only metadata is omitted from model requests.
- Production build, 135 frontend tests, 171 native tests (8 ignored) pass.
  Native checks cover unsaved defaults, persisted/migrated turn/send failures,
  interrupted turns and metadata exclusion from inference input. Transcript
  tests cover visible latest/historical failures, empty failed sends and normal
  cancellation. Chromium/WebKit at 980/1440 px pass the no-chat composer,
  draft configuration, in-app navigation, first send, failed-send persistence,
  retry without duplicate creation, retained text and follow-up error history.
  Existing chat/provider checks pass, including external-only first send with
  no local profiles and the local runner stopped. WebKit screenshot inspected.
- No release, Linux installation/service, model or tunnel changes.


## Active conversation compaction and live context, 30 October 2026

- Read-only Linux diagnosis of the chat titled autocompact found an 8192-token
  profile, 1322 reported input and 2048 output, an assistant reasoning-only
  message, idle status and no saved error. The old quarter-context generation
  cap caused the stop; finish_reason=length was only a notice. No user chat,
  model, setting, service or tunnel was modified during diagnosis.
- Replaced extract-only pre-request pruning with model-written conversation
  checkpoints and automatic continuation of the same user task. Triggers cover
  oversized input, streamed output approaching the reserved margin, known-context
  length finishes, and one HTTP/SSE provider context-overflow recovery. Internal
  generations can use remaining context instead of the old quarter-context cap.
- The selected model summarizes without tools. Checkpoints require four nonempty
  sections, preserve exact latest user text and a deterministic execution ledger,
  omit incomplete arguments, and remain quoted reference data. Completed tool
  operations are not replayed; paused partial calls get explicit not-executed
  results. Input token counts include the checkpoint/continuation exactly once.
  Before committing, the resumed request must fit below the working budget with
  continuation room. Failed/truncated/cancelled summaries keep prior state and
  full transcript. Retries, output compactions and total work steps are bounded.
- Token accounting includes summarization requests. Streaming occupancy is
  separate from cumulative spend; initial input counts are reused and generated
  text/reasoning/arguments update a local estimate until a fresh reported snapshot
  arrives. Early zero/partial usage does not freeze later progress. UI refreshes
  use the existing 120 ms batch and never call inference/tokenizer endpoints.
- Frontend displays compacting/completed/failed/stopped rows using existing
  disclosure/shine/Markdown styles. Failures remain outside the work disclosure;
  the ring drops to the new working context and resumes updating after compaction.
- Production build and 149 frontend tests pass. Native macOS tests: 192 pass,
  8 ignored; all-target Clippy passes. Added real run-loop tests with mock HTTP/SSE
  for midstream pause-summary-resume without another user turn, oversized input,
  bounded context rejection recovery, incomplete tool safety, invalid summaries,
  cancellation with partial usage, candidate size rejection and archive retention.
- Chromium and WebKit at 980/1440 px pass live context updates, active-compaction
  rows, checkpoint Markdown, same-task continuation and collapsed completed work.
  Visible failure and empty-chat/retry regression checks also pass. WebKit
  screenshots were inspected for disclosure, message and composer spacing.
- On Linux, the modified native files were tested in a separate source
  directory using existing build artifacts: 15 compaction tests and 19 stream
  tests pass (one real-model smoke test ignored). No runner/service restart or
  installed-app/source-checkout update. Model behavior itself was simulated by
  local mock providers without starting extra GPU generation.
- Reference implementation reviewed: [OpenCode compaction source](https://github.com/anomalyco/opencode/blob/dev/packages/core/src/session/compaction.ts)
  and [compaction configuration](https://opencode.ai/v2/docs/config#compaction).
  Local thinking control follows [llama.cpp server parameters](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md).
- No release is created.

## Model picker editing and passive tool estimates, 30 October 2026

- External entries open the existing connection form in Edit model mode, with
  prefilled public fields, Save model, Cancel and confirmed Delete model actions.
  Omitted credentials remain saved; edits retain the connection ID. Saving also
  selects the connection for the current chat. Deletion keeps conversation
  history and falls back to the internal selection for the current chat.
- Download model is the last internal menu entry and navigates to Discover.
  Neither picker action loads a model or starts the runner.
- Read files, Edit files, Terminal and Internet switches are restored, on by
  default. Skills keeps its prior opt-in default. Tool choices persist across
  reopen, filter the actual inference schemas and are enforced at execution
  even in Full access. Disabling a tool does not disable sending messages.
- Passive estimates include every capability, core instructions, enabled schemas
  and skill index for saved and unsaved chats. Draft estimates do not create a
  session or contact an inference/tokenizer endpoint. They remain approximate
  when a model is unloaded; exact request budgeting still occurs on Send.
- Production build and 149 frontend tests pass. Native tests: 193 pass, 8 ignored;
  all-target Clippy passes. Native coverage verifies default capabilities,
  persisted opt-outs, per-feature draft estimates without a model/session, and
  rejection of disabled tools before execution in Full access.
- Chromium and WebKit at 980/1440 px pass external add/edit/delete and cancellation,
  credential/history retention, internal download navigation, unloaded draft
  estimates, tool switches and external sending with the runner stopped.
  WebKit spacing screenshot inspected. No release or Linux service changes.

## Passive context ring, 30 October 2026

- The context ring uses the existing passive request estimate when current
  usage is unavailable, including unsaved chats and stopped/unloaded runners.
  Instructions, enabled schemas and retained history contribute to the estimate;
  cumulative spend is excluded. The tooltip marks approximate counts Estimated.
  Current measured usage, including a real zero, takes precedence. Invalid
  estimates are ignored; unknown context limits remain unknown.
- Production build and 151 frontend tests pass. Chromium/WebKit verify the
  stopped-runner/new-chat arc and tooltip, actual-count precedence and absence
  of runner starts, inference requests or saved-chat creation during estimates.
  No native runtime or service changes; no release.

## Interrupted-turn spacing, 30 October 2026

- Turns without a final answer leave 38 px before the following turn, including
  cancellation, errors and interrupted work. Completed-answer spacing is unchanged.
- Production build and 151 frontend tests pass. Chromium/WebKit geometry checks
  cover cancelled/error/interrupted turns and unchanged completed turns.

## User interruption in the transcript, 30 October 2026

- Cancelled turns show “Conversazione interrotta dall'utente” below their work
  disclosure, using the existing error-row spacing/entry animation with neutral
  text and a stop icon. The row is a status rather than an error alert and remains
  with its saved turn after follow-ups. Actual failures retain their error styling.
- Production build and 152 frontend tests pass. Chromium/WebKit confirm neutral
  color, placement outside collapsed work and retention after a follow-up.

## Compaction presentation, 30 October 2026

- Removed the separate Earlier context compacted disclosure above the transcript
  and its unused checkpoint-display helper. In-flow compaction history remains.
- An active compaction title adds “This could take a few minutes”; completed,
  stopped and failed titles omit it. Compaction and reasoning bodies now share
  font size, muted color, line height, Markdown whitespace and disclosure spacing.
- Production build and 150 frontend tests pass. Chromium/WebKit at 980/1440 px
  verify the active hint, removed duplicate disclosure, matching computed body
  styles, Markdown, shine lifecycle and automatic same-task continuation UI.

## Centered unsaved-settings bar, 30 October 2026

- The fixed save bar is horizontally centered in the content area, including
  wide windows. Production build passes; Chromium/WebKit at 980/1440/2000 px
  verify centering, unchanged scroll anchoring, viewport bounds and Cancel.

## Runner metadata and single-model external discovery, 30 October 2026

- The Rust-owned runner API publishes enabled profiles at GET /v1/models using
  GGUF headers and profile settings, before weight loading. It includes configured
  and model-limit contexts, verified reasoning domains/defaults and tool/thinking
  support, sampling defaults, architecture, quantization and parameters when known.
  Disabled profiles, filesystem paths and credentials are excluded. Unknown
  capabilities are not guessed. The versioned extension is documented in MODEL_API.
- The configured public endpoint is unchanged. An owned loopback facade serves
  the passive catalogue and forwards other requests to the owned native engine
  on an internal loopback port. SSE is streamed; upstream failures and request
  cancellation are preserved. Full Stop/process exit releases the public listener.
- Add/Save metadata discovery matches only the explicitly entered Model ID,
  authenticates with current or preserved credentials, and may use native /models
  as a fallback. It never imports catalogue neighbours or calls props, tokenizers,
  completion/load routes. Manual context wins; automatic data is reset when the
  endpoint/model identity changes. Unsupported/unreachable metadata keeps the
  manual connection usable. Redirects are disabled and responses/time are bounded.
- Detected context is used by the chat and context ring. Verified effort choices
  are available in the model's edit form and sent explicitly when selected. Other
  defaults stay with the provider. Public metadata never contains saved secrets.
- Production build, 150 frontend tests and 200 native tests pass (8 native cases
  ignored); all-target Clippy passes. Seven new native tests cover exact IDs,
  unknown/malformed/contradictory capabilities, offline profile metadata,
  round-trip parsing, credentials/manual overrides, persistence, fallback routes,
  changed identities, no imported neighbours, no credential-following redirects,
  passive catalogue reads, SSE/error forwarding and port release.
- Four opt-in real bundled-runtime tests pass on macOS with the existing tiny
  SmolLM2 model and isolated scratch settings: inference/context/metrics/Stop,
  active-work idle protection, HTTPS authentication/CA plus metadata, and headless
  service profile swaps/watchdog recovery. Catalogue reads before inference leave
  all model children unloaded. No user's runner/settings/chats/services changed.
- Chromium/WebKit verify single-model discovery in the UI, detected context and
  default effort, editing the effort and no inference/start or chat creation.
  Existing add/edit/delete, credential/history retention, Discover navigation,
  passive tools and external-chat checks pass at 980/1440 px. No release.

## Provider terminology and status accents, 30 October 2026

- Replaced user-facing Runner wording with Provider across controls, settings,
  Connect, activity, notifications/errors, tray and native setup/removal messages.
  Internal API/configuration keys, executable paths and service identities are
  unchanged. Current documentation uses the updated UI labels.
- Provider online has a light-blue border/background/glow/dot; the existing green
  treatment applies only to a loaded model. Loading/unloading and sleeping models
  do not receive the loaded accent. Home indicators follow the same distinction.
  Start/Stop hover rolls, progress states and reduced-motion behavior remain.
- The tray uses blue for ready/idle and green for a reported loaded model. Its
  existing passive model-list route supplies the state without loading weights.
- Production build, 150 frontend tests, 200 native tests (8 ignored) and all-target
  Clippy pass. Chromium/WebKit at 980/1440 px verify wording, actual dot colors for
  loaded/loading/unloading/sleeping/unloaded models, hover actions and stopped
  controls. Native icon tests verify both palettes. The isolated real headless
  runtime test verifies ready before inference and loaded after the first request,
  alongside existing profile-swap/watchdog/stop checks. Shell syntax checks pass.
- No release, user-service or startup-configuration changes. The temporary QA dev
  server is stopped after verification.

## One-command source launch, 30 October 2026

- npm start runs the native source app, syncing locked npm dependencies only when
  missing/changed and verifying the bundled runtime before preparing it if needed.
  A forced runtime preparation repairs invalid artifacts without accepting a stale
  executable-only cache hit. Existing valid Metal/Vulkan/CPU artifacts are reused.
- The launcher uses Node subprocess arguments without shell interpolation, supports
  spaced paths, adds the normal Cargo location to child PATH and normalizes PATH
  casing for Windows. It forwards CLI arguments and signals to the active child.
  Tauri uses --no-watch; frontend HMR remains enabled. No Git pull, OS dependency
  install, service change or occupied-port termination is performed.
- Real npm start -- --help and a warm --version run pass. Isolated scratch-project
  checks cover cold install, warm reuse, runtime preparation, spaced paths/arguments
  and setup failure preventing launch. A real occupied-port guard test confirms
  the listener is retained and launch is rejected. Both scripts pass syntax checks.
  Tests create no native app/provider session or persistent dev server. No release.

## Platform icon optical sizing, 30 October 2026

- Replaced edge-to-edge desktop resources with transparent optical margins, using
  the original shared SVG unchanged. Windows/Linux target a 42/48 live area;
  macOS uses Apple production-template sizes, from 14/16 and 28/32 up to 824/1024.
  Small/medium ICNS representations are adjusted separately to retain legibility.
- Added npm run icons:generate using the existing cross-platform Tauri SVG renderer.
  ICNS entries are deterministically ordered. macOS overrides its PNG/ICNS paths
  for both source builds and bundles; shared Windows/Linux assets include the
  complete desktop size set. In-app logo geometry is unchanged.
- Native cargo check and script syntax checks pass. PNG alpha bounds match the
  target live areas. iconutil successfully extracts all ten standard ICNS
  representations; each decoded 16–1024 px representation has the expected bounds.
  ICO frames validate at 16/24/32/48/64/256 px. All configured files exist, and a
  second generation is byte-identical. New macOS PNG visually inspected.
- No app/provider start, Dock restart, installed-bundle replacement or release.
  Restart/recompile the source app to use the new embedded icon.


## Cross-platform parity audit, 30 October 2026

The audit and remaining gaps are recorded in [platform parity](PLATFORM_PARITY.md).
Changes cover Windows WDDM utilization and optional read-only NVML/ADL sensors,
modern Radeon PMLog values, Mac GPU activity from the existing fresh authorized
power sample, native topology in Discover, the separate CPU runtime fallback,
Windows shell UTF-8/console handling, portable catalog paths, split GGUF case and
Unicode handling, and left-aligned Windows/Linux navigation. Native service
ownership/startup policy was reviewed and left unchanged. The actual Accelerate
requirements now match the macOS 13.3 minimum in the runtime and desktop bundle.

Checks completed locally:

- Frontend production build and all 151 tests passed.
- Rust library tests: 208 passed, 9 intentionally ignored. Relevant download,
  model deletion, memory, shell cancellation and sandbox tests are included.
- Real independent CPU inference generated 12 tokens. An explicit ignored
  CoreState integration test was also run successfully: a simulated missing
  Vulkan loader selected the real CPU executable, generated output, reported
  the selected runtime path and recorded the Activity warning. No user provider
  or service was started by these isolated tests.
- Windows GPU modules (including vendor ABI tests and PMLog parsing tests)
  cross-typecheck and pass Clippy with warnings denied. The runtime-selection
  Windows module/tests and actual Windows shell-construction block also
  cross-typecheck in isolated check crates. This is not native Windows sensor
  or PowerShell execution. Native CI includes those executable tests where
  applicable, but hosted machines do not validate physical GPU sensors.
- Chromium and WebKit platform fixtures at widths 610, 980 and 1360 verify
  navigation placement, centered provider status, sidebar control and viewport
  bounds. Native-window fixtures also verify right-side window controls and
  notification positioning below the titlebar. Screenshots were inspected.
  Browser checks do not prove physical window-manager interactions.
- Runtime resource verification, JS syntax and git diff checks pass. The
  regenerated Mac runtime reports minimum OS 13.3 in its Mach-O build command.

Native Windows testing was unavailable. A read-only local AMD diagnostic is supplied under
scripts/diagnostics; it was not run on the physical PC during this audit.
No driver/firewall/remote-access installation, user service change or release
was performed. A latest-package clean-OS installation matrix remains unverified.

The post-push native CI run
did not execute any steps and provides no new native test results.


## Native permission and telemetry parity follow-up, 30 October 2026

After the source-only audit, native Windows checks used an isolated copy with a
separate build directory. The user's source checkout, model files, provider
startup configuration and GPU driver were not modified.

### Permissions

Microsoft MXC 1.0.1 is now linked into the Windows app. Its exact 1.0.0 JSON
execution contract disables host-DACL mutation; only native base-container
support qualifies for automatic project execution. The actual PowerShell probe
also rejects unusable sessions. Independent source review checked the wire
schema, downgrade boundary, process cleanup and cancellation budget.

A transient **limited interactive-user** task ran the production Windows
sandbox module: **11 tests passed**, with one internal worker intentionally
ignored by the harness and explicitly invoked/asserted by its owning test.
The test flag required native support, so the security tests could not pass by
skipping an unavailable sandbox. Coverage includes medium integrity, global
file reads, project writes, denied external/registry writes, existing/new hard
links and junction escapes, host named-pipe baseline/denial, mutating host
process-handle denial, IPv4/IPv6 TCP, actual UDP packet rejection, native
executables after environment filtering, bounded output/time and cancellation
only after a child had actually started. A separate controlled LAN TCP/UDP
fixture on the Mac received only the unconfined baseline messages and no
contained traffic. The temporary task and listener were removed.

Normal/approved Windows commands now enter their Job Object before any startup
thread is resumed. Native full-application tests passed for Unicode output,
external cmd.exe invocation and bounded/cancelled execution. Session 0 has an
upstream MXC PowerShell initialization limit; it safely requests approval there,
while the interactive desktop test demonstrates the normal app path.

### Telemetry

- The production Windows sampler returned GPU utilization, dedicated VRAM,
  temperature and board power. The older
  ADL query returned zero while supported PMLog board power was available.
- On macOS, GPU temperature and activity were available without elevation.
  IOReport also returned GPU-domain power without the optional
  helper. Only supported sensor types/channels/units and measured counter
  intervals qualify. This is not total Mac/board consumption.
- Linux NVIDIA NVML and Intel Sysman, and Windows Intel IGCL, have exact ABI,
  counter conversion/reset, device identity and ownership tests. Corresponding
  physical Intel/NVIDIA hardware was unavailable. Windows/Linux GPU modules
  pass cross-target Clippy with warnings denied; official C headers were also
  compiled to check IGCL/Sysman structure sizes.
- NVIDIA protective stops require a positive allocation attributed to a provider
  PID. Merely opening a GPU node does not implicate that adapter.
- Unsupported/stale counters remain unknown. Mac initial sampling does not
  offer an unnecessary administrator prompt; the existing authorized helper is
  a fallback and was not installed, removed or reconfigured by these changes.

### UI and final checks

Windows delegates its outer border/radius/shadow to DWM rather than layering a
second CSS corner. Linux's transparent shadow gutter is 16 px, with native/minimum
sizes adjusted to preserve content dimensions. Chromium/WebKit alpha tests show
zero alpha at the outer viewport edges (previously 8/255 and 3/255). Platform
fixtures verify geometry, maximize/restore and resize areas; physical Linux
window-manager behavior remains untested.

The chat sidebar clips its own backdrop surface to the page radius. All main
sections and the chat Tools modal were checked in Chromium/WebKit for Windows,
Linux and Mac fixtures, including viewport bounds and absence of page errors.
Missing profile exposure now returns validation before a provider failure is
recorded: backend regression plus browser action checks confirm a toast without
a persistent error card.

Final project checks: **151 frontend tests**, frontend production build,
**216 Rust library tests on macOS** (9 intentionally ignored), and **193 Rust
library tests on Windows** (9 intentionally ignored) passed. The strict native
interactive sandbox suite above is separate from the non-interactive full
Windows suite. The Linux udev filesystem fixture is Unix-only because its real
sysfs names contain colons rejected by NTFS; its portable PCI parser remains
covered. A timing-sensitive process fixture's readiness allowance was increased
under parallel native telemetry load; its actual responsiveness assertion was
retained. Windows source hashes were compared with the validated local files.

No release was created. Native results came from local Windows and macOS
tests. Hosted CI provided no additional results.

## Paired chat, connections and native updates — 2026-10-30

The final source passed TypeScript, 158 frontend tests, five release-pipeline
tests, the desktop/chat production builds, and native Rust library suites on
macOS (228 passed, ten intentionally ignored) and Windows (204 passed, ten
intentionally ignored). Windows used an isolated audit checkout;
the user's checkout, models and installed services were not changed.

Real HTTP tests cover pairing, cookies, authentication, Origin/Host checks,
the chat-only RPC allowlist, SSE reconnection/revocation, incomplete requests
finishing after sharing is disabled, occupied ports and immediate same-port
restart with an active browser stream. Sharing leaves the inference provider
stopped until it is explicitly started. Independent review found and closed a
post-disable request-body race before the final tests.

Chromium and WebKit checked the mobile chat pairing/send/approval/reconnect/
revocation flow, all Connect routes and the updater UI across the three OS
layouts. Update installation calls were mocked in browser tests. A real temporary
artifact was signed and verified against the app's embedded public key, including
its signed version. The native installer replacement/relaunch still requires two
actual signed packaged versions; no fabricated app release was installed.

The new native dialog dependency exposed a Windows test-harness issue:
library test executables lacked Tauri's embedded Common Controls v6 manifest.
Windows MSVC builds now generate a sidecar for those executables. A native
fixture verified that this fixes the loader while preserving the application's
existing embedded manifest; no extra OS component was installed.

Chat resources are built before native CI tests and bundled independently of
the development Vite server. Native Linux validation remains pending while the
shared PC is running Windows. No release or tag was created.
