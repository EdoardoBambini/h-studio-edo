# Provider implementation review — updated 8 November 2026

This review compares hStudio's source with Ollama commit
`6362e0a30887bdd4f69e07a94e8a513383576204`, the bundled llama.cpp revision in
`runtime.lock.json`, and the official LM Studio macOS ARM64 package
`0.4.28+2`. It records implementation evidence separately from documentation and
from native execution. It is not a claim that every proprietary LM Studio
backend, GPU driver, operating system configuration or model has been tested.

## Changes applied

- GGUF classification combines explicit type/architecture, tensor-directory
  evidence and filename hints. Qwen MTP-only heads are distinguished from complete
  Qwen models containing MTP weights. Complete small models remain usable as
  primary models or ordinary drafts. Projectors and adapters cannot become chat
  profiles or ordinary speculative drafts.
- Explicit embedding-only/encoder architectures remain valid downloadable files
  but cannot be selected for generative chat profiles or speculative drafts.
  Ambiguous model titles do not establish an embedding-only role.
- Removed repacked Q4_0 and IQ4_NL tensor formats are detected before inference,
  including renamed files. Catalog hints identify conventional obsolete filenames;
  a complete inspected tensor directory takes precedence over a stale filename
  or informational `general.file_type` value.
- Draft methods include ordinary drafting, DFlash, MTP and EAGLE3. Pair validation
  rejects known architecture, layout, embedding and vocabulary mismatches.
  Unknown metadata is not evidence that a pair is compatible. EAGLE3's learned
  vocabulary mapping is treated separately from ordinary vocabulary equality.
- Catalog header inspection returns role and compatibility alongside the existing
  flat memory fields. Incompatible quantizations receive an error explanation
  rather than a misleading capacity assessment.
- Generic model-load HTTP 500 responses gain a bounded, sanitized cause only when
  it can be attributed to that model's current loading attempt. Status codes,
  response shape and unrelated errors remain unchanged. Ambiguous attempts retain
  the upstream error instead of borrowing another request's diagnostics.
- An empty or reasoning-only final generation is an error rather than a successful
  answer. Partial reasoning and reported usage are preserved; the app does not
  automatically repeat the request or its tool actions.
- Windows device discovery allows the initial DLL scan more time, following the
  concrete startup problem handled by Ollama. Acceleration installation remains
  cancellable; timed-out or cancelled probe children are killed and reaped.
- Automatic LAN addresses exclude link-local APIPA and overlay VPN addresses.
  Explicit network authorization and the Tailscale connection route are separate.
- External metadata discovery reads native LM Studio/Ollama metadata for the
  explicitly selected model, without loading a model or importing its neighbours.
  Named reasoning settings are used only when advertised. A model's training
  context limit does not establish Ollama's current allocated context.

## Coverage and decisions

| Area | Evidence examined | Result |
| --- | --- | --- |
| GGUF roles and compatibility | Ollama GGUF layers/projector/draft handling; LM Studio file resolver, GGUF domain classifier, draft metadata/compatibility modules; real Qwen header prefixes | Hybrid recognition and explicit compatibility checks added. LM Studio's Qwen domain classifier alone still treats the MTP head as an LLM. |
| Model loading, swapping, idle expiry | Ollama scheduler reference counts/load ownership; pinned llama.cpp router; hStudio admission/catalog transactions | Native multi-model LRU with configurable capacity; on-send chat loading, explicit panel controls and request-aware expiry. CPU/Metal admission checks reported max/effective footprints because native CPU scheduling assumes unlimited host memory and Metal's count is process-local. |
| Model errors | Ollama retained startup diagnostics; hStudio router and gateway | Safe cause preservation and one bounded pre-inference Auto load retry after correlated OOM and idle-peer release. No blanket inference or tool replay; fixed context is preserved. |
| RAM, dedicated VRAM and unified memory | Ollama fit/retry paths; LM Studio shipped guardrail module; hStudio memory guard and platform counters | Off/Relaxed/Balanced/Strict/Custom configure effective budgets. Layered RAM preset formulas and Apple AutoFit reserves were verified in LM Studio 0.4.28+2; applying device margins to dedicated VRAM is hStudio's extension. Custom retains independent limits and Auto calculations. Unified allocations are not counted twice. Fresh cold-load targets leave an operating cushion below emergency thresholds; small noncritical excursions can settle, persistent pressure first releases model memory while retaining the API, and critical/unresolved pressure stops the engine tree. These sampled safeguards are not an OS-enforced allocation cap. |
| Backend detection and selection | Ollama GPU discovery/driver compatibility; hStudio runtime selection and device policy | Windows initialization budget corrected. Existing hardware-scoped controls and CPU fallback retained. Enumeration does not prove all model kernels work. |
| Component installation | hStudio archive verification, staged runtime generations, cancellation and runtime probes; Ollama package/discovery structure | Preserve checksum-pinned optional per-user modules, private loading paths and atomic activation. No SDK installation or large system-wide bundle is introduced. |
| Local and remote inference | Ollama routes/Host/Origin handling; hStudio API allowlist, LAN keys, SSH loopback and Tailscale setup | Preserve inference-only exposed endpoints, authentication and browser-origin checks. Ollama's broader local management API is not a reason to expose ours. |
| Remote chat | hStudio transport scopes, pairing/revocation, Host/cookie/CSRF checks | Existing security boundaries retained; this is a different surface from an inference API. |
| External providers | Native model schemas, exact-ID discovery, request credentials/redirect policy and bounded streams | Native metadata support improved; no speculative inference or automatic catalogue import. |
| Linux startup/service | Ollama dedicated system account/install script; hStudio systemd UID/HOME/mount/GPU groups and ownership controls | Ollama's separate identity does not replace hStudio's same-user chat/tool semantics. No unnecessary service redesign. |
| macOS startup/service | LM Studio documented headless/login setup; hStudio LaunchDaemon identity/bootstrap/permissions/rollback and encrypted-volume diagnostics | Login startup is distinct from a service before desktop login. Preserve the current OS-specific design and FileVault explanation. |
| Windows startup/service | Ollama per-user app and documented external service setup; hStudio narrow privileged bootstrap and user S4U ownership | No password storage or LocalSystem inference/tools. Existing S4U/network/encrypted-file limitations remain explicit. This review is not a new physical Windows reboot test. |
| Downloads and updates | Immutable revisions/digests, Range validation, persistent queue, quarantine/atomic publication; archive bounds and signed update manifests | Existing integrity and recovery mechanisms retained. No competing downloader or unsigned update path. |
| Harness tools/plugins/skills | hStudio lazy tool discovery, approval boundary, streamed results, safe parsing and existing tests | Keep structured tool calls; plain text resembling tool syntax is never executed. Empty completion handling now fails clearly. |

## Useful differences not adopted blindly

The 8 November follow-up adds native multi-model residency, Auto context/GPU
fitting, actual prompt progress and a shared model control panel. Automatic RAM
planning now supports all three layered formulas verified in LM Studio's shipped
guardrail module: Strict 65%/85%, Balanced 75%/85%, Relaxed 85%/90%, with the
first coefficient applied to the first 16 GiB. Presets ignore saved Custom
thresholds, retaining those values for later use. Off disables protection;
Custom exposes independent reserve/limit settings. The preset formulas and
reserve functions were checked through the inert guardrail factories and
controlled numeric replay (20 cases), using retained REA Evidence
`ev_329a5f1d1cab1681722b1894876cfd6fa70b3df83ad740bbf54d7f518e952dcc`.
This verifies those functions, not LM Studio's complete runtime policy.

Initial Auto fitting can reduce context to available memory. A retry does not
rewrite an explicit context choice or replay a possibly accepted inference POST.
The native model-load API accepts an alias, not a fresh context override; an
Auto load retry frees idle peers and refits through the same configured preset.
Cold loads refresh only their own automatic allocation target under the catalog
transaction lock. Already-active presets retain their exact arguments. Native
fitting observes current device memory; host admission includes known dedicated
GPU spill. A model whose minimum known host allocation cannot fit the current
RAM reserve/budget is rejected before loading; absent reports remain unknown.
This does not promise that every model fits in Auto: driver allocations, working
buffers and other applications can still exhaust memory. The bounded existing
explicit-load retry remains separate from inference forwarding; a submitted
generation or tool call is not replayed.
Service identities remain OS-specific and preserve hChat's same-user tool
semantics, rather than adopting Ollama's dedicated Linux inference account or
running Windows inference and tools as LocalSystem.

The follow-up implementation adds backend-scoped PCI selections where the
engine establishes them, and an OS-confirmed logical key for a sole built-in
Apple Silicon GPU. Unknown UUIDs and ambiguous device identities are not guessed.
An isolated, generated synthetic model now checks actual initialization,
offload, prompt evaluation and decoding. Native Metal and Vulkan checks passed;
this does not establish every CUDA/HIP/SYCL driver or every model kernel.

The follow-up also adds encoded tensor footprints, supported KV/state layouts,
configuration-dependent memory previews, Metal allocation guidance, per-layer
partial placement, coordinated split-GGUF downloads, private IPv6 LAN listeners
and correlated load-error diagnostics. Memory estimates remain planning
guidance; these changes do not replace or retune the user's memory-protection
policy. See the [completion report](reports/2026-11-06-provider-completion.md).

## Verification and limits

The [development report](reports/2026-11-06-provider-audit.md) records exact
executed tests, failures and corrections. Unit and protocol tests cover malformed/truncated headers, removed
formats, complete versus auxiliary models, draft pairing, generic/error HTTP
responses, request admission, cancellation and metadata boundaries. Native smoke
tests use isolated data and ports and do not replace personal services, models
or connection settings. Native Windows GPU/kernel and physical before-login
reboot behaviour cannot be established by running a Windows-shaped fixture on
macOS or Linux.

LM Studio evidence is static shipped-code analysis plus an isolated replay of its
reviewed pure domain classifier, not a full GUI/inference execution. The final
proprietary native draft-compatibility RPC has not been decompiled. Its current
source package is not public; our report does not imply otherwise.

## Primary references

- [Ollama scheduler](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/server/sched.go)
- [Ollama runner/loading diagnostics](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/llm/llama_server.go)
- [Ollama GPU discovery](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/discover/runner.go)
- [Ollama model information and routes](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/server/routes.go)
- [Ollama API schemas](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/api/types.go)
- [Ollama explicit thinking metadata](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/types/model/thinking.go)
- [Ollama Linux installer](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/scripts/install.sh)
- [Ollama Windows distribution](https://github.com/ollama/ollama/blob/6362e0a30887bdd4f69e07a94e8a513383576204/docs/windows.mdx)
- [LM Studio official distribution](https://lmstudio.ai/download)
- [LM Studio native model metadata](https://lmstudio.ai/docs/developer/rest/list)
- [LM Studio headless operation](https://lmstudio.ai/docs/developer/core/headless)
- [GGUF specification and sidecar naming](https://github.com/ggml-org/ggml/blob/master/docs/gguf.md)
