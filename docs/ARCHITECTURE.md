# Architecture

hStudio runs local text and image models behind one provider lifecycle and a desktop control room. Releases bundle pinned llama.cpp and stable-diffusion.cpp runtimes. The application uses the MIT license; models, runtimes and operating-system components retain their own licenses.

## Shared implementation

| Layer | Choice | Responsibility |
|---|---|---|
| Desktop shell | Tauri 2 | Native window, file selection, tray and login startup integration. |
| Interface | React, TypeScript, Vite | Status, model library, discovery, and connection instructions. |
| Core | Rust | Settings, filesystem scanning, GGUF headers, HTTP, downloads, process ownership and telemetry. |
| Text inference | Bundled, pinned `llama-server` executable | Lazy model execution behind the Rust-owned API on loopback port 8082. |
| Image inference | Bundled, pinned stable-diffusion.cpp runtime | On-demand image jobs controlled by the same provider owner and API. |

The same Rust core and interface sources are built for Linux x64, Windows x64 and macOS on Apple Silicon (arm64). These are the three release targets; Intel Macs are outside the release matrix. Platform-specific adapters handle the small parts that differ, rather than maintaining separate applications. Tauri uses the operating system WebView; it does not bundle Chromium. See the [Tauri architecture](https://v2.tauri.app/concept/architecture/).

Model weights remain outside the application bundle. After installing a release, the user downloads or scans a model and starts the provider; no separate inference executable needs to be installed or selected. Runtime preparation builds or acquires the pinned text and image engines and packages their libraries and license notices. Runtime revision changes are application release changes.

## Runner ownership

The desktop and remote chat share a compact monospace visual system, local fonts,
semantic icons and reusable surface recipes. See the [interface design system](UI-DESIGN-SYSTEM.md).

The interface calls the inference service **Provider**. API/settings keys,
service identities and code identifiers retain their existing `runner` names.
An online provider without loaded weights uses a blue accent; green denotes a
loaded model. The tray applies the same distinction using passive model status.

hStudio owns one provider lifecycle and starts its bundled text and image engines on demand with structured arguments. Start and Stop control inference; Stop preserves the chat/control owner so external-model conversations can continue. Explicit Quit shuts down the ordinary owner, while Provider before login retains its registered owner. The local inference API binds to `127.0.0.1:8082` by default. hStudio does not silently take ownership of an existing operating system service or change its ports, files or GPU settings.

The router starts without preloading weights. All valid model configurations form its lazy runtime catalog; the public API only lists and accepts configurations whose API access is enabled. Rust-owned hChat requests authenticate to a process-private inference route. Submitted inference requests load models, with up to two resident by default and configurable capacity. The provider control panel also exposes explicit Load/Unload through the existing authenticated owner/paired-chat controls, never through public inference management routes. Native LRU handles idle eviction; CPU/Metal shared-memory admission uses verified footprints before allowing co-residence. An HTTP health result alone cannot prove that weights are loaded or inference is using the GPU.

The integration boundary is llama.cpp's [server API](https://github.com/ggml-org/llama.cpp/tree/master/tools/server). Endpoint availability and response shapes vary by runner revision. Unavailable statistics are displayed as unavailable, rather than converted to zero or fabricated. Router health, model readiness, request activity and process ownership are separate facts.

## Model library and exposure

The library is an index of paths selected by the user. Scanning reads GGUF headers and file metadata; it does not copy, move or modify model weights. Adding the LM Studio model directory is therefore a useful interoperability path. Permissions still apply: a system service with `ProtectHome=true` cannot read an ordinary home-directory library merely because a desktop scanner can.

Discovery is not a compatibility certificate. Draft models, multimodal projectors and individual shards are not independent chat models. A profile must point to the right complete artifact set and use settings supported by the bundled runner. Context allocation, KV cache, backend, GPU layers and speculative decoding belong to a runnable profile, not to a directory name.

Disk capacity and VRAM are tracked separately. Multiple models can remain on disk while only one fits on a 24 GB GPU. Closing a chat or unloading a model does not delete its files.

## Discovery without another app's marketplace

The public catalog integration queries Hugging Face directly. LM Studio's documented Discover flow also uses Hugging Face; embedding LM Studio's proprietary interface or relying on an undocumented private catalog is unnecessary. Existing LM Studio GGUF downloads remain ordinary local files. See [LM Studio's download workflow](https://lmstudio.ai/docs/app/basics/download-model) and [app terms](https://lmstudio.ai/app-terms).

The intended public Hub flow is:

1. Search model repositories through `/api/models` with a GGUF filter.
2. Read a repository's resolved commit and file metadata, including sizes and LFS SHA-256 where available.
3. Select an artifact explicitly; pin the resolved revision in its download URL.
4. Stream into a temporary file, verify the size and published SHA-256, then rename it into the library.

A Git blob ID or Xet hash is not necessarily the SHA-256 of the downloaded bytes. Missing verification metadata must be reported rather than invented. Private/gated repositories and license acceptance are separate account flows; the public catalog does not bypass them. Sources: [Hub API](https://huggingface.co/docs/hub/api), [repository file metadata](https://huggingface.co/docs/huggingface_hub/en/package_reference/hf_api), [file downloads](https://huggingface.co/docs/huggingface_hub/en/package_reference/file_download).

## Telemetry and sessions

Home groups Overview and API access in one workspace sidebar. Overview owns the
provider/resource dashboard and runtime-log view; API access owns harness
connection setup. API access retains its internal `connections` location identity
for direct links and history, while Home is selected in the main rail for both
sections. There is no separate Activity or API access rail button.

With section navigation collapsed, hovering a main rail button renders a
slightly translucent sidebar preview. Its surface clips 4px at the top, left and
bottom without shifting the contents or right edge from the full sidebar’s
coordinates. The preview uses the same 180ms motion and 120ms opacity transition
as ordinary section navigation. Switching hovered root pages replaces its
contents without restarting that transition. Page navigation keeps the preview
while hovered. Desktop dialogs and previews render in the same app overlay
context, outside animated page containers; the higher dialog backdrop covers
the preview and ends its hover. A dialog retains the stable rail control as a
return-focus target. Opening the full sidebar for the same root replaces it without
another opening animation. Preview controls are simplified, but retained rows
reuse the full sidebar’s hierarchy, styling and spacing. Hovering alone has no
navigation, setup or model-loading side effects, and selecting an entry does not
force the full sidebar open.

Settings uses searchable General, hChat and Provider sections with one draft
and a shared save/discard boundary. Chat instructions and tool availability
are global settings; per-conversation model, reasoning, image size and approval
mode remain local to the session.

Projects are persisted independently from chats. Their named workspace can
contain multiple canonical folder roots and opt into cross-conversation
context. Removing a project clears assignments without deleting transcripts
or filesystem contents. The backend applies workspace permissions to all roots
and validates project operations at the owner/remote boundary. Remote clients
may assign conversations to existing projects, but cannot configure or remove
projects or choose folders on the host.

Three-dot actions use the shared floating menu; desktop right-click actions
use Tauri's native menu API with the same actions and disabled state. Native
menus retain at most one active popup resource because GTK can return from
popup creation before dismissal. macOS application menus dispatch navigation
and About events to the existing main window and use the coordinated quit path.

Machine telemetry describes the computer running hStudio. A remote HTTP endpoint does not automatically expose the remote host's RAM, GPU temperature or process list. Such fields remain unavailable without a separately implemented host adapter.

The application can observe inference activity and timings returned by its runner and requests observed by the runner. It cannot reconstruct all conversations, tool executions or project names from a llama.cpp slot. External agents own their history. A model's decode rate, prompt-processing rate, time to first token and total request duration are different measurements; the interface must label them separately.

Large hChat transcripts use a windowed renderer based on
[TanStack Virtual](https://tanstack.com/virtual/latest/docs/chat). The selected
conversation's raw messages remain available to the client; this is display
virtualization, not incremental fetching of older history. A full-height scroll
surface represents every turn while only nearby turns mount their Markdown,
tools and attachments. Unknown heights are estimated until measured, then
cached. Visible position, end-follow and disclosure expansion are retained as
rows leave and re-enter the rendering window. The provider's history, context
accounting and compaction remain independent of this display window.

## Startup and shutdown

**Provider before login** is the first startup setting, off by default. It applies
immediately and controls future Linux systemd boot startup, without starting or
stopping the current runner. While enabled, the other desktop startup values are
true and locked: app login startup, tray startup, runner startup with the app, and
close to tray. Disabling boot startup leaves those values true and editable.

With boot startup off, each desktop option can be configured normally. **Start
runner with app** does not register a login entry by itself; it invokes the same
idempotent Start action when the app opens. **Start in the system tray** applies
only when app login startup is enabled. Source development preserves an existing
native startup entry instead of registering a Vite-dependent executable.

The [Tauri autostart plugin](https://v2.tauri.app/plugin/autostart/) supports desktop
login startup. [Tray events differ on Linux](https://v2.tauri.app/learn/system-tray/),
so a tray context menu is the portable way to show the window or quit. Desktop
environments may require an AppIndicator extension. The app remains usable from
its normal launcher when a tray is unavailable.

The normal desktop owns its bundled inference process as the signed-in user.
It needs no installed OS service. Every Start path, including tray and app startup,
uses this ordinary runner while **Provider before login** is off. The process action
and settings gate serialize mode changes, so a delayed startup scan cannot revive
an old owner after Stop or a completed transition.

Enabling before-login startup is an explicit, stopped-only transaction: preserve
the desktop startup choices, configure native integration through OS approval,
and select that service as the runner owner. Opening the app never installs it.
Turning the option off removes the native integration, restores the saved desktop
choices, and returns ownership to the desktop. The initial scan, tray and GUI use
the same Start/Stop path. An existing live service is reused; no parallel engine
is launched. Linux systems without systemd can still use ordinary inference.

Linux uses systemd as the normal user, with a private same-user socket and fixed,
scoped PolicyKit controls. macOS uses a system LaunchDaemon as that same user,
with a root-protected owner-only activation socket and private control channel.
Windows uses a small protected SCM bootstrap to create a passwordless,
privilege-reduced token for the installing user. The separate provider process
uses authenticated local named pipes; the bootstrap never loads models or tools.
Shared controller code owns framed commands,
supervision and complete shutdown. OS-specific modules register and authenticate
the native owner; the HTTP inference API cannot administer these integrations.

Native removal is scoped to app-created integration. Windows removes its
registration and fixed protected bootstrap, without changing personal-folder
permissions or deleting a user profile. Unix cleanup removes known managed system artifacts, released IPC
files and verified service caches without recursively deleting user directories.
Unknown files, models, downloads, credentials and source remain intact. See
[service lifecycle and removal](SERVICES.md) for the native scope and removal
limits. A stale Unix socket is removed only after exclusive ownership of its
private lock proves the old runner has exited.

The tray's runner action uses that same control path. Its label changes between
Start, Starting, Stop and Stopping, and transitions disable the action. An icon
badge is green when ready, amber during transitions and red for an active error;
a stopped runner has no badge. Native polling uses a lightweight private status
request and continues independently of the webview, without scanning model files
or collecting a full telemetry snapshot.

Model search, metadata inspection, file scanning and downloads belong to the
desktop app. A service-backed snapshot combines the runner's telemetry with the
desktop's library and download jobs. Stopping inference does not cancel a model
download or discard its progress; quitting the desktop ends its download session.

The desktop persists its download queue separately from the headless runner's
settings. Pause and Resume operate on one stable job ID and original destination;
retrying never creates another history card. A bounded, atomically replaced
journal records the pinned revision, expected SHA-256 and progress. Opening it
does not access the network: interrupted jobs return paused with progress based
on the actual partial file. Explicit Resume uses the original folder even if the
default download folder changed. Invalid journals are preserved separately before
starting a new queue; they do not delete partial files.

Quitting with active downloads asks whether to pause and quit. Confirming waits
for checkpointed workers before stopping the runner and exiting. A failed
checkpoint leaves the app open. Closing into the tray keeps downloading. After a
crash, the same local queue returns paused; resuming is explicit rather than
automatic. Completed-file fingerprints avoid rehashing all large models at startup;
an uncertain existing completion is verified against SHA-256 on explicit Resume
without overwriting it. This follows the single-item paused/interrupted model of
[Electron's download API](https://www.electronjs.org/docs/latest/api/download-item)
and [HTTP range semantics](https://www.rfc-editor.org/rfc/rfc9110.html#name-range-requests),
without adding Electron or changing inference providers.

## Model configuration identity

The owner reconciles complete discovered primaries and verified image bundles into
persisted per-model defaults before desktop or headless provider startup. Existing
configuration IDs, API names and overrides remain intact. Optional variants are
independent saved configurations sharing the same model files. The frontend does
not generate serving defaults.

Downloaded cards open the common model-settings editor. Its capability header
uses known metadata, and the final Info tab contains the existing model metadata
and file details. The card’s shared action menu lists variants in a submenu;
variants are not rendered as nested card rows. The same editor is used from the
hChat model selector. Model ID is the public serving name (`apiAlias` internally),
not the persisted configuration UUID. Auxiliaries groups Vision, Acceleration
and LoRA in reusable cards; memory estimates stay in General.

Text defaults record their discovery root. Removing that root suspends the group,
including file-symlink imports whose actual weights live outside the root. Saved
settings survive unavailable mounts and re-adding folders. Scan results carry the
owner-resolved configuration IDs so browser paths need not resolve filesystem
symlinks or Windows path casing.

Local hChat stores a configuration ID separately from its current API alias. The
owner resolves the alias immediately before inference. API visibility does not
control local availability: public catalogs and requests are exposure-filtered,
while internal agent requests use a process-private credential and configuration
binding. Proxies strip these internal headers. The private credential never enters
browser state, exported client settings or persisted session files.

Preference saves preserve the owner's current model configurations atomically.
A model editor save modifies just its selected configuration, preserving concurrent
auxiliary discovery, other models and general settings. Catalog transactions keep
existing admission and rollback guards. A visibility-only edit republishes the
public catalog without unloading the engine or interrupting an existing stream.

## Trust boundaries

The frontend receives structured data and invokes a small set of Rust commands. It does not receive an unrestricted terminal, filesystem or remote administration capability. The native core validates paths and inputs at the boundary. Remote model descriptions are data; they are not shell instructions or frontend HTML.

Public downloads contact Hugging Face only when invoked. External harnesses contact the app's inference endpoint. The design has no required account, analytics service, automatic model update or online license check. An optional catalog can become unavailable without invalidating local GGUF files or the installed app. See [offline operation](OFFLINE.md) for what must be archived to reproduce an installation.

The integrated agent runs in the active provider owner: the desktop process normally, or the before-login owner when configured. Each chat
selects a local model configuration by stable ID or a saved external OpenAI-compatible model. API names are resolved when making a request, so renaming them does not change a saved chat's selection.
External chat inference is independent of the bundled runner's process state.
Changing a chat's model preserves its transcript and does not change another
chat's selection. Chat rename changes only its metadata. Permanent deletion
removes the session JSON, abandoned save files and in-memory/draft state without
a trash or app recovery mechanism; model files and provider connections remain.
Filesystem snapshots and backups are outside that deletion guarantee.

File and terminal tools are always available: Ask mode permits reads and project
edits, confines automatic project commands, and requires approval for broader
changes and external network requests. Full access removes those prompts within
OS permissions. Tools execute on the desktop computer even when inference uses
an external provider. Their results and retained conversation then form part of
the next request to that provider. Agent tools are not exposed by the HTTPS
gateway or service IPC; external harnesses retain their own workspaces and
permissions. Core file, terminal and internet schemas are always included;
optional skills add an index and load their bodies on demand.

The native stream parser accepts structured function calls, validates their
completion and arguments, and separates their progress from response/reasoning
text. Tool-call markup emitted as text is a diagnostic, never executable input.
Markdown is rendered without executable model HTML or automatic image fetches.
The runtime's tokenizer/template supplies exact internal input counts when
available; fallback UTF-8 estimates and provider-reported usage are labeled
separately. Usage snapshots are cumulative per request rather than deltas.
See [integrated agent](AGENT.md).

### External agent providers

Provider connections are native-owned, bounded records. The frontend receives
non-secret model summaries and sends an opaque connection ID in chat selection;
it cannot put an arbitrary inference target into a model-generated tool call.
API keys and custom header values live separately from session history in
`agent/connections/models.json`, protected with Unix `0700`/`0600` permissions or
a Windows owner/System DACL. They are not included in public list responses or
application error messages. This store uses OS permissions rather than an
encrypted keychain. Saving a connection performs a bounded metadata lookup for
its exact model ID. It never imports neighbouring entries, loads a model or sends
a completion. Sending a chat request initiates inference.

The outbound protocol is OpenAI-compatible Chat Completions, including SSE,
structured tools and optional reported usage. Native Anthropic/Gemini formats
are not adapted. Missing context/reasoning metadata stays unknown; see
[model metadata](MODEL_API.md) for discovery fields and precedence.
Remote connections require certificate-verified HTTPS. Clients merge the bundled
webPKI roots with native OS trust (macOS Keychain, Windows current-user Root,
Linux system CA locations), so trusting another installation's managed CA uses
the same platform setup as Connect. Both chain and hostname verification remain
enabled. Plain HTTP is restricted
to localhost or literal private/loopback addresses; mDNS HTTP names are rejected
to avoid DNS rebinding. Requests disable redirects and proxy-environment
handling so configured authentication does not move to an unselected host.
Custom headers cannot override transport framing. There is no insecure TLS
bypass; another hStudio instance must use a trusted HTTPS endpoint, an
available private HTTP endpoint, or user-managed loopback forwarding.

## Secure inference boundary

The private engine listens on loopback. The optional LAN gateway serves only
allowlisted inference routes on private interfaces and requires a named API key.
Remote harnesses use an SSH tunnel over Tailscale to a separate loopback endpoint;
SSH and the tailnet authenticate that connection. No public HTTPS gateway,
certificate authority or router forwarding is part of this setup.

Admin/control routes and the private control socket are never forwarded.
Credential material is separate from settings and excluded from snapshots and
provider exports. The gateway strips client authorization before the private
engine hop and disables proxy-environment handling for that loopback request.
See [connections](CONNECTIONS.md) and [secure access](REMOTE_ACCESS.md).

Filesystem scans and process transitions run on blocking workers. Brief state locks and independent frontend busy states keep navigation and unrelated operations responsive. Changing a running router's catalog requires stopping it, because llama.cpp reads its profile INI at startup. The app preserves profile configuration when a model directory is temporarily unavailable.

Per-profile INI sections use llama.cpp's native router options, including `ctx-size`, sampling, `model-draft`, `spec-type` and speculative draft settings. Baseline allocations use batch 512, micro-batch 256, f16 KV caches and native fit with the selected memory-protection profile's device margin (1 GiB for Balanced), or Custom's configured VRAM reserve. Fitting can adapt automatic GPU allocation; explicit context and layer counts stay fixed. Profiles can override flash attention and fit; DFlash defaults to flash attention enabled. These are operational defaults, not a guarantee that every model/context fits a device.


The Settings page keeps a separate draft. Its save bar remains visible while
scrolling; leaving the page requires Save or Discard. Closing that dialog cancels
navigation and retains the draft. Save failures remain on Settings, and edits
made while saving are not overwritten by the earlier save result. Disabled
network transports blur/inert their controls immediately from the draft, without
pretending unsaved changes have already reached the listener.

Sampling defaults are read from GGUF `general.sampling.*` metadata when available.
Unknown values are not described as model recommendations. Null profile fields
leave native model/runtime inheritance intact; a client request overrides profile
fallbacks. Provider context and GPU layers default to Auto; new profiles inherit
them. Auto context uses internal `contextSize: 1`, native `ctx-size = 0` and an
explicit fit floor, distinct from fixed Model limit (`contextSize: 0`). Fitting
may change automatic dimensions only. Loaded allocations are read from the child
and published as actual limits; unknown Auto allocations are omitted from
harness exports. Explicit saved allocations remain unchanged.
Sampling, output budgets, reasoning effort and speculative draft counts are not
maximized: increasing them is not a general quality or performance improvement.
The maximum context can require substantially more memory than a short allocation.
See [profile semantics](PROFILES.md).


The desktop provider and the before-login service use the same load budgets and
allocation-error recovery policy. Recovery releases model instances as their
work finishes and keeps the API online. Process ownership is independent of
memory policy. Unix groups are cleaned before reaping their root PID. Windows
retains a kill-on-close Job Object.


GPU telemetry exposes an explicit dedicated/unified/unknown topology and validated
adapter-wide physical counters. Home uses one shared physical-memory pool for
unified devices; discrete GPUs retain separate VRAM and host RAM bars. Windows
D3D12 capability detection is distinct from PDH global usage measurement; DXGI
process budgets never stand in for a model subprocess's or adapter's usage.
Linux DRM descriptors and Windows process counters help attribute GPU activity
to the provider's processes. Process RAM accounting excludes Linux task and
thread entries and uses PSS, or macOS physical footprint, before an RSS fallback.

### Chat integrations

`integrations.rs` owns reviewed connection metadata and private credentials.
`integration_transport.rs` uses the official MCP Rust SDK for lifecycle and
protocol negotiation with bounded stdio/HTTP transports.
`integration_auth.rs` owns interactive OAuth callbacks and private refresh
credentials; configuration changes invalidate pending grants.
`integration_catalog.rs` imports metadata from the official registry,
`integration_install.rs` manages the pinned private Node.js runtime for reviewed commands, and
`integration_skills.rs` copies reviewed instruction packages.

The agent receives fixed discovery/call tools and bounded schema pages rather
than all server schemas. Its existing approval, cancellation, token accounting
and service-ownership guards apply. Desktop setup commands use the same active
owner as the chat; the remote browser and public inference API cannot administer
MCP connections, credentials or skill imports.

Catalog read recovery is separate from mutations: metadata requests use visible-
window retries and bounded backoff, while source mutation, install and OAuth
flows remain explicit. Source order is persisted under the marketplace store
lock and validated against current membership. Native folder selection uses the
platform callback API and returns through an async channel.

Resource charts sample the host and provider descendant trees without duplicate
PIDs or Linux threads. CPU is normalized by logical cores and needs a warm-up
sample. Memory uses Linux PSS, macOS physical footprint (including Metal), or
Windows private resident bytes; charts do not sum shared RSS mappings. Unknown
attribution falls back to a total-only bar. An attached desktop app outside the
headless owner's process tree is not included in that owner's attribution.
Process sampling reuses the existing snapshot cycle with a two-second cache.

Memory protection uses `memoryProtectionMode` with Off, Relaxed, Balanced,
Strict and Custom. Presets resolve effective RAM/VRAM budgets for load admission
and fitting. Stored Custom values are used in Custom mode. Existing settings
are normalized when loaded. Disabled becomes Off, manual thresholds become
Custom, and otherwise Balanced is selected. Off skips hStudio's load budgets
and recovery after inference allocation errors. The runtime still applies its
hardware and driver limits.
