# Integrated agent

The Agent page can use the app's enabled API profiles or a saved external
OpenAI-compatible model connection. It does not require Node or a separate
agent installation. Open a chat, select a model and optionally add a project.
For an internal model, start the runner; the first request loads the selected
profile through the same router used by external clients. External models work
while the app's runner is stopped.

## Model connections

The model selector groups enabled app profiles under **internal** and saved
connections under **external**. **Add model** connects another Llama Deck
instance, a local OpenAI-compatible server, or a hosted compatible API. Enter its
API base URL and exact model ID; an API key is optional for endpoints that do
not require authentication or use a custom authentication header. Display name,
provider name/ID, context limit and custom headers are connection options. A
base URL without an API path defaults to `/v1`; a custom API path is preserved.
Do not include `/chat/completions` in the base URL.

Remote endpoints require HTTPS with normal certificate verification. HTTP is
accepted only for `localhost`, loopback or private LAN IP addresses. For local
HTTP, use the host's private IP rather than an mDNS hostname. Redirects and
proxy-environment handling are disabled; credentials are sent only to the saved
endpoint. The client loads public roots and the OS's trusted certificate
authorities. For another Llama Deck installation using managed HTTPS, export
its public CA and trust it on the client computer using the Connect page's
platform instructions. macOS uses Keychain trust settings, Windows the current
user's Root store, and Linux its system CA bundle. The endpoint's certificate
must also cover the hostname or IP used in the URL. There is no skip-verification
option. A new chat turn creates a client with current trust settings;
an in-progress turn is not reconnected. An external server may instead be
reached through a user-managed local SSH forward using a loopback HTTP URL.

These connections use the OpenAI-compatible Chat Completions protocol. Native
Anthropic or Gemini request formats are not translated; use a compatible
endpoint if offered by the provider. Tool calls must arrive as structured API
function calls. Unknown context limits and reasoning capabilities remain
unknown, rather than being inferred from a model's display name.

Add model and Save model query the provider's model catalogue using the configured
credentials and import metadata only for the exact Model ID. This fills the
context and verified reasoning choices when exposed. A manual context override
wins. Other listed models are never added. The edit form exposes the detected
reasoning levels for that chat. Providers without metadata remain usable manually;
discovery never calls a completion, props or model-load endpoint. See
[model metadata](MODEL_API.md) for the field contract.

Provider credentials are saved separately in `agent/connections/models.json`
under the app's per-user data folder. Unix files use mode `0600` inside a `0700`
directory; Windows uses a protected owner/System ACL. This is permission-protected
storage, not an encrypted credential vault. Session files and frontend model
summaries contain a connection identifier and non-secret metadata, not API keys
or custom header values. Removing a connection removes its saved credentials;
existing chat transcripts remain. A connection cannot be removed while a chat
is actively using it.

## Sessions and tools

Sessions contain the selected project, internal profile or external connection,
tool choices, full transcript, reasoning returned by the model, tool results and
reported token usage. They are
saved under the app's data folder in `agent/sessions`. Closing the window to the
tray keeps a turn running. Quitting cancels active work; opening after a crash
marks interrupted turns and never automatically replays commands.

Right-click a chat in the sidebar to rename it or permanently delete it.
Deletion removes its session file, unfinished temporary saves, in-memory entry
and unsent draft. It uses no trash, recovery journal or undo action. Other chats,
model files and provider connections are preserved. Active turns must be stopped
before deletion. This removes the app's copies; it does not promise forensic
erasure from filesystem snapshots, external backups or the storage device.

The composer contains model, project, permissions, tools and attachments. User
messages appear on the right; assistant responses use the conversation column.
The topbar toggles the conversation sidebar. A model can be changed or a project
added, replaced or removed in the same idle chat without clearing its transcript
or unsent text. Changing a project updates the working folder and the scope for edits without
approval. Earlier messages do not grant permission to change a previous project.
The model selection belongs to that chat, including changes between internal
and external models. Sending a conversation to an external model sends its
current instructions, retained conversation and required tool results to that
endpoint. File and terminal tools still execute on the computer running the
desktop app, with that chat's permission mode.

File reading, file editing, terminal and internet tools are enabled by default,
including chats without a selected project, and can be disabled independently
in Tools. Disabled tools are absent from requests and rejected by execution,
including Full access mode. Skills remain optional. File tools
accept absolute paths; relative paths use the selected project or the account's
home folder. Reads and edits are bounded, existing-file writes require exact
expected content, and cancellation terminates command descendants.

Internet tools search the web and fetch public HTTPS pages. Search uses Exa's
anonymous hosted MCP endpoint, or an optional SearXNG HTTPS server with JSON
search enabled. The public-page network restrictions and output limits apply in
both permission modes.

## Permissions

New chats and older chats without a permission mode use **Ask for approval**:

- File reads, directory listings and text searches use the account's OS access
  without asking for approval.
- File writes and edits inside the selected project run without approval.
  Changes outside the project, or any change without a project, ask for approval.
  Resolved paths determine the scope, including symlink targets.
- Project terminal commands can run without approval only inside an enforced
  sandbox with project-only writes and no network. Broader execution requires
  approval of the exact command. If the OS sandbox is unavailable, commands ask
  for approval rather than running unrestricted automatically.
- Every internet query or page request asks for approval.

**Full access** runs file, terminal and internet tools without those approval
prompts, including outside the project. OS permissions, output/time limits,
concurrent-edit protection and cancellation still apply. This mode does not
request administrator rights or install a service. Changing mode requires an
idle turn. Denied approval becomes a tool result, not a successful operation.

Terminal commands use Windows PowerShell on Windows and POSIX `/bin/sh` on
macOS/Linux. The tool schema states the active shell, including when the custom
system prompt is empty. Windows commands run without an extra console window;
the child uses UTF-8 pipe input/output so Unicode paths and command results are
preserved. This does not change the encoding chosen by commands when they write
files, and it does not add permissions or load the user's PowerShell profile.

The project shell sandbox uses macOS Seatbelt (`sandbox-exec`), Linux
Landlock with a syscall filter (kernel Landlock ABI 3 or later), or native
Windows ProcessContainer through the bundled Microsoft MXC Rust SDK. On
compatible Windows 11 hosts, project commands run with read access to local
drives under the user's OS permissions, project-only writes, denied network
and host pipe access, isolated UI resources and no registry writes. Pre-existing
hard links in a project require approval; newly created link escapes are denied
by the native filesystem policy. Network-share projects require approval.

Windows first probes the requested policy and actually starts the isolated
PowerShell before permitting automatic execution. Unsupported OS builds or
unusable sessions request approval; a failed sandbox never silently runs the
command unrestricted. MXC is linked into the app and needs no separately
installed SDK, service, extra account, administrator setup or host ACL grants.
Full access also stays within the signed-in account's OS permissions.

Windows PowerShell uses UTF-8 and process-local execution-policy settings;
no persistent PowerShell policy is changed. Cloud/API-token environment
variables from the GUI are not inherited. Native ProcessContainer's default
UI subsystem restriction is adjusted only enough for PowerShell to initialize;
clipboard, input injection and external UI resource access remain denied.

The SDK is pinned to 1.0.1. Its stable JSON execution contract is used through
the SDK's in-process raw adapter to explicitly set
`fallback.allowDaclMutation=false`; the typed request API does not expose this
control. Only the native `base-container` tier is accepted. No legacy ACL-mutating
or unrestricted fallback is enabled. The app probes the equivalent typed policy
and the actual execution request remains fail-closed if native support changes.

Windows background service / SSH session 0 has an upstream limitation for
USER32-importing workloads: PowerShell can fail during initialization even when
the API probe advertises support. The actual shell probe detects that failure
and requires approval there. Normal desktop chat runs in the interactive user
session. See [MXC issue 1465](https://github.com/microsoft/mxc/issues/1465),
[Windows support](https://github.com/microsoft/mxc/blob/main/docs/backends/process-container/os-version-support.md)
and [network enforcement](https://github.com/microsoft/mxc/blob/main/docs/backends/process-container/networking.md).

Windows unconfined/approved commands are created suspended, assigned to a
kill-on-close Job Object, then resumed through documented Win32 APIs. This
prevents a fast descendant from starting before the cancellation group exists.
The native confined backend establishes its own containment before execution.

Missing or unusable sandbox support on macOS/Linux uses the same approval
fallback. Linux confines writes with Landlock and blocks network/IPC access and
filesystem metadata operations that the kernel cannot scope to a project. A
command needing those operations must request broader execution with approval. Shell commands needing access outside the sandbox can request
`outsideProject: true`; this never bypasses Ask-mode approval.

Native tool calling depends on the model's chat template. The local runtime is
asked to parse its native tool format into API calls. A model response that
contains tool-call markup as ordinary text is reported as a compatibility error;
it is never interpreted as a command to execute. Invalid, incomplete or
interrupted tool calls do not run. Tool preparation, approval, execution and
results are streamed separately from response text.

The app's detected reasoning effort levels appear in the model selector when
available; otherwise it uses the profile/model default.

## Skills

Built-in skills cover code review, debugging and research. Additional skills use
the [Agent Skills format](https://agentskills.io/specification): a named directory
with `SKILL.md` frontmatter (`name`, `description`) and optional supporting files.
The app discovers the project's `.agents/skills`, its own `agent/skills` folder,
and explicitly selected folders. Add or remove folders in the session's Tools
panel. Skill bodies do not enter the prompt until requested. Loading a skill does
not bypass the session's file, network or command approval rules.

## Prompt weight and context

New chats contain the app’s default system prompt in the editable System prompt
field. Saving an empty field sends no system-role message, including no hidden
app-default or operational prompt. Tool permissions are still enforced by the
app. Optional skill discovery and compacted conversation context use ordinary
user-role context when the system prompt is empty. Existing chats that used the
old implicit default are migrated once; explicitly cleared prompts stay empty
after reopening.

The core instruction is deliberately short. Only enabled tool schemas are
included; enabling Skills adds its schema and index. Project content and entire
skill manuals are not injected at session creation. Completed-turn reasoning remains
visible in history but is omitted from subsequent user turns; reasoning needed
by an unfinished tool loop is retained.

The Tools panel estimates the added core instructions, tool definitions and skill
index, including each capability's incremental cost and loading each skill.
Unsaved chats use the same estimator without creating a stored session. Opening a
chat, changing its model and viewing estimates never contact a model endpoint.
The pinned runtime wakes sleeping models even for input-token requests with
`autoload=false`, so background estimates stay approximate. An explicit Send
uses the native tokenizer and chat template for exact request/context budgeting;
reported provider usage remains the source of actual consumed tokens.

If exact counting is unavailable, including external connections, the interface
labels an estimate based on actual UTF-8 request bytes divided by three and
rounded up. Draft text and skill-body load costs remain estimates. The retained
request includes project instructions, tool schemas/results, current-turn
reasoning and the current conversation checkpoint. Disabling Skills updates the
request and its count; it does not erase messages or tool results already in the
conversation. Text attachments explicitly become user-message content and
contribute to context.

The provider's reported `usage` is shown separately: the latest request's input
and output, cumulative request input/output and reported reasoning/cache details
when present. Repeated streaming usage snapshots are not added as token deltas.
Missing or interrupted usage is marked incomplete rather than presented as an
exact zero; reasoning/cache details are subsets, not extra tokens added again.
For known model contexts, compaction is automatic before an input request gets
large and while streamed reasoning, text or tool arguments approach the working
budget. The current task can span multiple checkpoints without another user Send.
A stream is paused before the hard limit; the same model writes a tools-free
checkpoint, then the task resumes from it. A known-context length finish and one
provider context-overflow rejection can also recover through this path. The
summary preserves objective, requirements, decisions, execution state and next
steps. Exact latest user text and a deterministic tool-result ledger accompany
it. Incomplete tool arguments are never executed; confirmed actions are not
replayed by the harness.

Input/stream thresholds reserve a quarter of context (256–8192 tokens) plus a
128-token margin for summarization. This reserve does not cap the internal
model's response: generation can use remaining context while live compaction
monitors it. Internal input counts use the native tokenizer when available.
Summary generation may disable thinking through the local runtime's template
switch; external providers retain their existing request-output cap. Unknown
context has no invented automatic budget and must be supplied for compaction.

Checkpoints replace only working input, never the saved transcript. They are
quoted user-role reference data, not system instructions or authorization. A
checkpoint is committed only after its four sections are complete and its next
request leaves room to continue; failure/cancellation keeps the prior checkpoint.
Summary requests and known usage count toward cumulative spend; estimated tokens
do not. The workflow has bounded retries/output compactions and the existing
step limit. Compaction appears as an expandable work row with a shine while it
runs. Oversized exact user tasks or unusable summaries produce a visible saved
turn error instead of silently dropping instructions.

## Internet and trust

Web search works without an account or API key using the
[official Exa MCP service](https://exa.ai/mcp). Anonymous requests have public
rate limits; the app reports quota and provider failures instead of fabricating
results. Ask mode requires approval of the query; Full access authorizes
internet requests for that chat. This uses a hosted search provider separately
from the selected inference connection. It receives the shown query and
your public IP, not the full conversation. Review queries for private information;
the app does not automatically attach project files. Search highlights
keep returned context small; page reading is a separate request that also asks for approval in Ask mode.

To use your own search provider, enter a SearXNG HTTPS address in Tools; many
public instances disable JSON requests. Clear the address to return to Exa.
Wikipedia remains a separate knowledge search, not a claim of general web
coverage. Page reading and Wikipedia also need no API key. See the
[SearXNG Search API](https://docs.searxng.org/dev/search_api.html) and
[MediaWiki Search API](https://www.mediawiki.org/wiki/API:Search/en).

HTTP inference never grants agent tools to remote clients. Agent execution is
owned by the desktop, even when the runner is an optional before-login service.
It is not part of the inference gateway or headless control protocol. Public web
tools reject private, loopback, link-local and reserved addresses, validate and
pin DNS results, recheck redirects, bound content and do not forward the app's
credentials or proxy environment. Chat messages and reasoning render Markdown,
including headings, lists, tables and fenced code. Model HTML is not executed;
images become explicit links instead of automatic network loads.

The protocol follows the bundled llama.cpp server's
[chat-completion and tool-calling API](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md).

## Conversation work log

Each user turn groups assistant commentary, reasoning and tool operations into a
compact work log. A tool call and its matching result share one expandable row;
its summary shows the command, path or query. Reasoning and detailed tool output
remain available through disclosures. Approval controls stay outside the
collapsible log so they cannot disappear when the log is closed.

While a turn is active, its log opens and shows `Working for …`. On successful
completion it changes to `Worked for …` and closes; the final assistant answer
stays visible below a subtle divider. Cancelled, failed and interrupted turns
have distinct labels and do not promote partial text to a final answer.

Turn start, elapsed duration and outcome are stored in the transcript. Elapsed
time includes tool execution and approval waits. These fields never enter model
requests or token counts. Old transcripts without timing data remain readable;
the app does not invent their duration. A crashed turn is marked interrupted,
without assuming when it stopped or replaying its tools.


## Model activation and memory

Selecting a model or opening a chat only changes desktop session state. Actual
loading/switching is initiated by Send. The idle timeout, sleep policy and
one-model limit remain unchanged. Runtime model states feed the status control:
loaded models show their profile name; loading/unloading phases show their names;
sleeping/unloaded models leave the control at Provider online. Matching router stop
logs supplement the pinned catalog, which has no unloading state of its own.

The context ring shows occupancy of the current request, including streamed
reasoning, text and tool arguments. Existing stream refreshes update it every
120 ms without extra model/tokenizer requests. Live estimates are marked with ~;
reported usage replaces them, with input/output cache/reasoning counted once.
An early usage snapshot does not freeze later progress: only subsequent
unreported output is estimated. Cumulative spend and draft text do not fill the
ring. Model changes invalidate stale counts; successful compaction installs the
smaller working-context count. Rich usage details remain in Tools.
When no current measured count exists, the ring falls back to the passive
request estimate (instructions, enabled tools and retained conversation), also
for an unsaved chat or stopped/unloaded runner. The tooltip marks it Estimated;
known current usage takes precedence. No model/tokenizer endpoint is contacted.

The runner has independent sampled RAM/VRAM protection; see [memory protection](PROFILES.md#memory-protection).
App context defaults to 32k and new profiles inherit it. The explicit Model limit
policy remains available, and is not a guarantee that a model fits the host.

Message creation timestamps are persisted separately from model-visible content.
Date and time appear beside Copy on message hover/focus, using the user's locale.
Old messages without a reliable timestamp do not receive a fabricated date.


A protective memory stop emits an error toast while any page is open. Its
persistent reason appears in an absolute application notice above the page.
It remains anchored while scrolling or navigating, without occupying page layout.
Closing it acknowledges the backend error while keeping the runner stopped and
its protective restart latch intact. Important notices are measured so toasts
start below their full height; icons and close controls stay vertically centered. Dedicated VRAM and system RAM are protected separately; detected unified
memory uses one physical pool without a second VRAM total.

Streaming Markdown fades only newly appended text; settled text remains unchanged.
Reasoning disclosures show a one-line content preview when collapsed and Reasoning
when expanded. The active turn heading and currently streaming reasoning or
executing tool heading share a moving shine with their chevrons. Completed and
approval-waiting rows do not shine. Animations respect reduced motion. Empty tooltip content produces no tooltip or
focus wrapper; disabled controls use a single explanation.

Power draw remains visible when unavailable. On macOS, the eye control opens an
explicit authorization dialog for the optional root-owned launchd sampler. It
uses fixed powermetrics GPU sampling arguments, no password storage or sudoers
changes, and persists across restarts. The same dialog removes its daemon and
files without affecting inference services, models or user data. Unavailable or
stale readings stay unknown. The value is GPU power, not whole-computer power.

Internal chat sends require a ready inference API, not merely an active process;
starting/stopping operations keep Send and Enter gated. External providers do
not depend on the local runner. Chat runtime notices/errors use toasts at the
upper right rather than static conversation banners; modal form errors remain
inside their dialogs.

Internal controls use the default arrow cursor in enabled and disabled states.
Enabled text-entry fields and editable text areas use the text cursor. Native
window resize edges retain their directional resize cursors.

A shared Presence component retains toast, important-notice and approval content
for its exit transition; keyed updates do not replay entry. Height transitions
move neighboring content. Important-notice height updates the toast CSS origin
directly, avoiding whole-app React renders on every animation frame. Collapsed
chat sidebars stay mounted but inert/hidden and keep their scroll position.
The runner's hover roll applies only when the status and action labels differ.
Page changes fade and travel 8 px along the rail order over 220 ms. Direction is
set only when navigation commits, including history and settings save/discard.
Relative positioning keeps fixed controls viewport-anchored; captured scrollbar
geometry follows the moving page. Reduced motion disables the page transition.

The Agent composer also renders without a saved chat. Native `agent_draft`
provides canonical defaults without persisting a session or loading a model.
Model, project, permissions and instructions can be configured on that draft;
the first send creates/selects the saved chat and applies its configuration.
New chat opens a draft, rather than adding an empty sidebar entry. Draft text
and configuration survive page changes within the app, and send retries reuse
the created chat while retaining unsent text on failure.

Turn failures remain visible after the work flow, outside its disclosure.
`turnError` persists with each user turn, including interrupted turns and older
session-level errors migrated on load. Rejected sends persist separately as
`sendError`, without adding an unsent message to model history or changing an
active turn. An accepted send clears that error. These UI metadata fields stay
out of inference requests; cancellation is not shown as an error. Toasts remain.
