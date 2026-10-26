# Validation

## Checked locally on macOS arm64

- TypeScript check and production Vite build.
- Packaged macOS application built with its runtime inside the app resources;
  ad-hoc code signature and every packaged runtime SHA-256 verified.
- Native desktop app launched successfully; no startup panic observed.
- Four provider-export tests: exact model aliases, allocated context, bounded output
  budget, remote loopback forwarding and shell quoting.
- Rust tests for GGUF input limits, path validation, complete shard sets, runner
  process ownership and occupied-port preservation.
- Eight core unit tests pass, including download lock contention, descriptor-clone
  lock release, corrupt-partial
  recovery and a destination-filesystem preflight that preserves existing files.
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check`.
- Actual Hub download using pinned `ggml-org/models` revision and stories260K GGUF:
  resumed from 64 KiB, exact SHA-256, receipt and no-overwrite check.
- Actual inference using the bundled pinned llama.cpp engine and SmolLM2 135M GGUF:
  no executable override, isolated app settings, real generated output and token
  usage, allocated context 2,048, parsed metrics, restricted CORS and port released
  after stopping the owned process.
- Browser visual inspection of all six views at desktop and compact sizes; missing
  native measurements remain unavailable. Browser inspection is not a native
  WebView end-to-end test.

The real inference test was also repeated against the runtime extracted from
the actual macOS application bundle, after packaging and signing.

The test model and native evidence live in ignored `artifacts/`; they are not
shipped or uploaded as source. Tests do not modify the existing Linux server.

## Other platforms

The initial CI run
passed native engine compilation, Rust tests and desktop
compilation on Linux x64, Windows x64 and macOS arm64. That run preceded the
additional real-inference and network-download checks in the release workflow.

The supported release targets are Linux x64, Windows x64 and Apple Silicon macOS
arm64. A configured workflow is not evidence that a particular release run
passed; record its actual run and artifact links when available. Native inference
on Windows or Linux is not implied by the local macOS arm64 smoke test.

Signed/notarized distribution and completely offline source rebuilds have not
been validated. See RELEASES.md and OFFLINE.md for the distinction between using
an installed application offline and reproducing a build with no network.
