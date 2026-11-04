# Validation

Checks are run locally unless a GitHub Actions run is explicitly requested.
CI and release workflows use manual dispatch; source checks gate native builds,
and matrix jobs cancel their siblings after a failure.

## Shared application

- `npm test` covers context accounting, conversation traces, tool rendering,
  model selection, remote-chat transport, memory estimates, connection exports,
  updater policy and manual links.
- `npm run build` builds the desktop UI and the separate browser-chat bundle.
- `cargo test --lib` covers native state, settings, GGUF metadata, downloads,
  model lifecycle, chat/tool policy, compaction, transport security and services.
- `cargo clippy --lib --tests -- -D warnings` checks the Rust core and fixtures.
- `npm run test:runtime` runs actual bundled inference, headless lifecycle,
  model switching, idle timeout during generation, LAN authentication and key
  rotation, SSH endpoint isolation and a real agent turn. It uses an isolated
  tiny-model fixture rather than the user's model catalog.

These fixtures do not install services, alter network configuration or change
normal app data. Optional public-web tests, native service installation tests
and release signing checks require their documented explicit test environment.
A passing CPU fixture does not certify GPU drivers or a particular large model.

## Automatic checks and resource charts

The Memory protection header switch is tested for persistence, both RAM/VRAM
policies, ignored thresholds while disabled and live re-enabling validation.
Real-runtime fixtures start an engine with disabled protection and otherwise
impossible reserves, and switch protection off/on without replacing the running
process. Chromium/WebKit checks cover disabled content, retained threshold
values, Save/Cancel, and both appearance themes.


Catalog metadata recovery is exercised in Chromium and WebKit, including a
transient detail-read failure recovering without a Retry button or package
installation. Native freshness/backoff and cancellation fixtures retain the
previous cache, deduplicate concurrent checks and allow closing settings during
read-only work. Update checks share one request across the rail and Settings,
reuse their check interval and never begin a download automatically.

Shared Add menus are checked for per-section actions, matching dimensions,
viewport-edge placement, keyboard navigation and focus restoration. Cancelling
a custom connection/import or failing its save preserves the selected filter;
only a durable creation selects Custom. The asynchronous folder picker keeps its originating menu item or button
visible, disabled, and labelled “Select folder(s)…”. Long skill/plugin content is bounded and scrollable in
both details and installation review. Source drag and keyboard reordering
persist per content type, apply to browsing/search including Hugging Face, and
reject stale source membership. Model source identity survives queue resume and
validated receipt scanning without network-based sorting.

Resource fixtures cover overlapping process roots, Linux thread exclusion, PID
reuse, CPU warm-up/normalization, unknown/overlapping chart values and unified
memory. Native process accounting runs on macOS; real monitor and accounting
code also pass isolated Windows/Linux target compilation with the unchanged GPU
collector stubbed. These target checks do not claim native execution on those
OSes. Resource legends and square controls are visually checked in Chromium and
WebKit in Light/Dark, including mobile input size and retained sidebar borders.

## Catalog workspace and system skills

The unified Models and Plugins/Skills workspaces are exercised in Chromium and
WebKit, including light/dark themes, fixed sidebar widths at different window
sizes, global sidebar controls, page/chat/sidebar navigation, delayed catalog scroll
restoration and a first-message callback arriving after leaving Chat. Navigation
does not invoke inference, model configuration or provider startup. The Downloads
popover opens for new work and stays closed after dismissal during progress updates.

API profile creation keeps Models visible on cancel, save failure and a pending
save; only a successful creation navigates to API access. Opening and closing
GGUF/plugin/skill dialogs never adds a Back/Forward destination. A plugin's
included skill opens directly over the same catalog, with a local modal back
button restoring its parent plugin. These flows are exercised in Chromium and
WebKit against the application, including creation failures and deferred saves.

Extension creation shortcuts open a fresh, focused chat draft without creating
an inference request or starting the provider. Browser checks cover both Create
actions, preserved drafts under React StrictMode, hidden Add placeholders and
keyboard selection. Connection cards open informational public details or custom
configuration, with modal-local back navigation and preserved sign-in context.
The Create plugin system skill's documented local recipe is refreshed and
installed in a native fixture without executing commands or adding MCP processes.

The Extensions and hChat sidebar checks cover matching row dimensions, project
groups, desktop/mobile layouts, compact two-column cards, disabled markers,
all-source search and filter restoration. A transfer recorded before the panel
mounts remains visible, including an indeterminate meter until it completes.

Shared catalog controls are checked in Chromium/WebKit for square triggers,
menu placement at window edges, keyboard access to disabled-item explanations,
focus restoration and row/action event isolation. Settings stay open during folder
and marketplace mutations. Automatic model discovery tests cover overlapping
requests, changed directories, and off/on transitions rejecting stale results.
API profiles and connection guides share one page without a sidebar or duplicate
version footer.

Marketplace fixtures cover persistent source settings, source removal retaining
installed items, commit/revision-bound installation review, changed local packages,
archive/path limits and model download prerequisites. Optional live fixtures fetched
the actual OpenAI skills/plugins and community catalogs and installed isolated
skill packages and portable MCP configuration, preserving license notices. They
did not connect user accounts or execute package scripts.

A selected-package live fixture installed the actual Cloudflare plugin, including
its 316-file reference skill, nine skills in total and its MCP configuration. It
checked display metadata, a real PNG icon, Markdown details and group off/on state
against agent discovery while retaining files. Figma presentation was checked
against its actual `agents/openai.yaml`. Catalog listings omit instruction bodies;
details are read separately. Isolated OAuth fixtures verify that off/on and editor
saves preserve completed grants while invalidating old callbacks; changing a
destination or credentials still revokes the previous grant.

Portable root `plugin.json`/`mcp.json` fixtures exercise inline OpenAI overlay
precedence and declared skill/connection/app summaries. Receipt-backed uninstall
tests retain independently replaced skills, remove owned components and private
references, and remain usable after removing a catalog source. New commands are
denied to paired remote-chat clients, including Full access clients.

Workflow identity fixtures run a model-to-MCP loop and record host-resolved names
and icons before work/approval. They reject model-supplied presentation fields,
cap deduplicated icon storage, preserve completed history and verify that neither
model requests nor token estimates include UI presentation metadata.

Provider health fixtures distinguish initial gateway/connection failures from
persistent startup failures, failures after readiness and late probes belonging
to a replaced process. Startup does not create a misleading 502/503 notice.

Image-generation tests use an actual isolated HTTP image endpoint, validate the
saved artifact and remove it through permanent chat deletion. Paired HTTP tests
verify image authentication, safe content headers and denial of desktop-only
marketplace/provider configuration. Browser checks render app-owned image artifacts
and keep arbitrary external image URLs as links. Skill imports/installations bind
approval to reviewed content and remain desktop-only administrative operations.

Custom GGUF files use the persistent download queue, resume path and SHA checks.
Native tests and a real pinned download exercised checked partial handles,
no-overwrite behavior and redownload. Symlink/hardlink tests preserve unrelated
sentinel files; Windows handle helpers were cross-compiled separately. Full Windows
and Linux native app behavior was not exercised for this change. Shared Rust/browser tests do not substitute for those native runs.

## Startup and access checks

`boot_diagnostics.rs` tests actual resource access, storage write probes,
profile-specific model checks, bounded project metadata reads, FileVault output,
Linux encryption evidence and mount-unit dependencies. Generic missing files
are not described as confirmed encryption failures. A missing individual model
must not block other models or external chat.

The Linux privileged helper has sandbox scenarios for registration, quoting,
permissions, partial failures, rollback, removal, mount paths and malformed
requests. The macOS helper has sandbox cleanup and launchd scenarios, including
runtime staging, path validation and cancellation. These test the privileged
scripts without modifying the test host's native registrations.

Read-only startup checks covered macOS and Linux. The Linux check verified
provider availability, API responses and access to configured model files.
These checks do not establish cold-boot behavior for a newly compiled app.

## Browser verification

The startup-limit card and unavailable-chat page were exercised in Chrome and
WebKit at desktop and mobile widths. Cases cover absent cards when no issue is
reported, the action below the startup switch, long resource paths, text wrapping,
viewport width and centered unavailable content. Browser fixtures mock native
commands and HTTP bootstrap responses; they do not certify native installers or
mobile hardware keyboards.

## Windows verification

Windows startup identity must be checked under the actual worker token, not
inferred from installer success or a task's configured run level. The native
isolated probes exercised ordinary home/Desktop/Documents access, child
PowerShell, HTTPS, loopback and LAN binding with the expected user SID in session
0. A separate privilege-reduced probe confirmed that the child is not an
administrator. Test tasks, markers, child processes and protected staging were
removed after the probes.

The production MSVC build and SCM fixture also passed with that account. A
subsequent read-only `Get-LocalUser -SID` check identified its `PrincipalSource`
as `MicrosoftAccount`; its SID matches both recorded Agent identities. These
tests therefore cover a Microsoft-account-connected local SAM user, not only
an unconnected local account:

- The actual worker ran in session 0 with the expected user SID and a
  non-administrator token. A child PowerShell authenticated its private control
  pipe and matched the worker's PID and identity.
- Real Vulkan inference generated a response. Windows attributed dedicated VRAM
  usage to the model process tree.
- Agent file writing, reading and terminal execution worked in a selected
  project. A separate turn without a project used the installing user's home.
- An Administrators-owned credential store with explicit user-SID permissions
  remained readable and writable by the normal-user worker.
- Automatic/manual startup settings, repeated Start/Stop, voluntary Stop staying
  stopped past the recovery delay, and removal passed. Model/data contents and
  ACLs remained unchanged; temporary native registrations were removed.

A full restart before login, domain configurations, EFS and
Windows-authenticated network shares require dedicated target-machine evidence.
Entra-only startup is detected as unsupported. Tailscale was not installed on
the Windows fixture host, so its live daemon integration was not exercised there.
Ordinary HTTPS success does not prove access to credential-bound resources.

## Security boundaries

Remote chat accepts only its chat command allowlist, validates its peer network,
Host and Origin, and uses route-bound HttpOnly/SameSite cookies. Projects can be
changed only on the desktop. Inference gateways never forward administration or
the private control protocol. Named pipes reject remote clients and authenticate
both ends against the expected Windows user.

External-provider credentials are retained only on the same origin. Changing a
scheme, host or port clears omitted secrets before any metadata request. A
native HTTP regression verifies that the new origin receives neither the old
API key nor old custom headers. Metadata and inference clients reject redirects.

Chat rendering escapes raw HTML; structured tool calls are validated before
execution. Text that resembles a tool call never becomes a command. Full access
changes app approvals and does not bypass operating-system permissions.

## Chat integrations

The MCP fixtures cover stdio and Streamable HTTP initialization, pagination,
bounded JSON/SSE messages, cancellation, child-process cleanup, OAuth discovery
and refresh, credential redaction and connection revision checks. A pending
approval cannot authorize a replacement destination. Remote chat clients cannot
change connections, install integrations or import/remove skill packages.

An isolated OAuth server exercises the actual browser callback protocol,
including rejected state/issuer values, persisted credentials, refresh after
restart and callbacks invalidated by removal or configuration changes. This
does not certify a third-party account's consent screen or registration policy.

The optional `integration_install::npx_live_tests` download a pinned private
Node.js runtime and a reviewed memory-server package into a disposable fixture.
The generic `npx` path was exercised on macOS. Its Windows and Linux behavior has
not been exercised natively in this change.

The Extensions workspace was checked in Chromium and WebKit, in both themes and at
narrow desktop widths. The checks include secret-safe edit forms, explicit
command/install approval, skill import/removal, browser sign-in status updates,
registry pagination and setup requests resolved from cached metadata. As with
the other browser fixtures, these UI checks mock native commands. Rejected
authentication checks immediately expose sign-in without duplicating a saved
connection on retry. A separate App fixture checks setup requests outside Chat,
the unsaved-Settings navigation guard and listener cleanup under React StrictMode.

Marketplace reorder regression checks use actual pointer motion/capture in Chromium
and WebKit instead of synthetic HTML drag/drop events. They cover keyboard drop,
Escape cancellation, background metadata completing after a reorder, and persisted
source order. Model-folder rows keep one-line ellipsized paths with the remove
control aligned to the right. Native multi-folder picking uses the callback API.
Progressive catalog tests hold one source pending while another completes, verify
immediate results, then reject the slow source without removing ready cards.
