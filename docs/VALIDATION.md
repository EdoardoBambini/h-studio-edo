# Validation

## Current source iteration

Locally verified on macOS arm64, using isolated test settings and the bundled
pinned engine:

- TypeScript check, 17 frontend unit tests and production Vite build.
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
  explicit Stop stays stopped, an unexpectedly terminated runner is restarted,
  and daemon SIGTERM releases the API port and private socket.
- Real CPU inference through CoreState, context allocation, token usage, metrics,
  origin restriction and owned-process cleanup.
- Live Hugging Face pagination returns 48 repositories on two pages. The pinned
  downloader's existing network test covers resume, SHA and refusal to overwrite.
- Browser visual/interaction QA: locked sections are blurred and inert, navigation
  works during a pending stop, exports include all profiles, context/draft/flash
  settings save, live search rejects stale results, load-more appends results,
  auxiliary downloads remain usable, and compact views have no horizontal overflow
  or JavaScript errors. These are explicit test fixtures, not production fake data.
- Eleven sandboxed installer scenarios verify rollback after partial failures,
  previous active/enabled state restoration, foreign-unit rejection and incomplete
  rollback reporting. The harness refuses root and never changes OS services.
- Portalled tooltips remain visible beyond card clipping and flip/shift at window
  edges. Themed selectors pass keyboard, outside-click and modal Escape checks;
  numeric fields preserve decimal input and keyboard stepping.
- Rust formatting and `cargo clippy --all-targets -- -D warnings`.

`npm run test:runtime` runs both opt-in native inference tests after fetching the
pinned 105 MB smoke model. Reports/screenshots are in ignored `artifacts/`, never
committed or shipped. Tests do not require or modify the existing Linux service.

## Platform and deployment limits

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
