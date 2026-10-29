# Integrated agent

The Agent page uses the app's local runner and enabled API profiles. It does not
require Node, an external agent installation, a hosted model account or another
inference provider. Start the runner, open a chat, choose an exposed profile
and optionally add a project from the composer. The first request loads the model through
the same router used by external clients.

## Sessions and tools

Sessions contain the selected project, profile, tool choices, full transcript,
reasoning returned by the model, tool results and reported token usage. They are
saved under the app's data folder in `agent/sessions`. Closing the window to the
tray keeps a turn running. Quitting cancels active work; opening after a crash
marks interrupted turns and never automatically replays commands.

The composer contains model, project, permissions, tools and attachments. User
messages appear on the right; assistant responses use the conversation column.
The topbar toggles the conversation sidebar. A model can be changed or a project
added, replaced or removed in the same idle chat without clearing its transcript
or unsent text. Changing a project updates the working folder and the scope for edits without
approval. Earlier messages do not grant permission to change a previous project.

File reading, file editing, terminal and internet tools are always available,
including chats without a selected project. Skills remain optional. File tools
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

The project shell sandbox uses macOS Seatbelt (`sandbox-exec`) or Linux
Landlock with a syscall filter (kernel Landlock ABI 3 or later). Windows currently asks for approval of commands
in Ask mode because there is no bundled equivalent write-confinement mechanism.
Missing or unusable sandbox support on macOS/Linux uses the same approval
fallback. Linux confines writes with Landlock and blocks network/IPC access and
filesystem metadata operations that the kernel cannot scope to a project. A
command needing those operations must request broader execution with approval. Shell commands needing access outside the sandbox can request
`outsideProject: true`; this never bypasses Ask-mode approval.

Native tool calling depends on the model's chat template. The app's detected
reasoning effort levels appear in the model selector when available; otherwise
it uses the profile/model default.

## Skills

Built-in skills cover code review, debugging and research. Additional skills use
the [Agent Skills format](https://agentskills.io/specification): a named directory
with `SKILL.md` frontmatter (`name`, `description`) and optional supporting files.
The app discovers the project's `.agents/skills`, its own `agent/skills` folder,
and explicitly selected folders. Add or remove folders in the session's Tools
panel. Skill bodies do not enter the prompt until requested. Loading a skill does
not bypass the session's file, network or command approval rules.

## Prompt weight and context

The core instruction is deliberately short. Core tool schemas are always
included; enabling Skills adds its schema and index. Project content and entire
skill manuals are not injected at session creation. Completed-turn reasoning remains
visible in history but is omitted from subsequent user turns; reasoning needed
by an unfinished tool loop is retained.

The Tools panel estimates the added core instructions, tool definitions and skill
index, including the incremental cost of Skills and the cost of loading each skill.
These are estimates derived from the actual serialized UTF-8 payload (bytes / 3,
rounded up), **not the model tokenizer**. Chat-template formatting and model
tokenization vary. Disabling Skills updates the request and its estimate; it does not erase
messages or tool results already in the conversation. Text
attachments explicitly become user-message content and contribute to context.

The runner's actual `usage` is shown separately after inference: the latest
request's input and accumulated generated tokens. For known profile contexts,
the agent reserves output room and compacts earlier complete turns into an
explicit short extract when its estimated budget fills. The full transcript
stays saved and can be inspected; the extract is not described as a complete
semantic summary. An oversized current turn is rejected instead of silently
discarding its instructions. Unknown context is delegated to the runner and has
no fabricated automatic budget.

## Internet and trust

Web search works without an account or API key using the
[official Exa MCP service](https://exa.ai/mcp). Anonymous requests have public
rate limits; the app reports quota and provider failures instead of fabricating
results. Ask mode requires approval of the query; Full access authorizes
internet requests for that chat. This uses a hosted search
provider, while inference stays on your runner. It receives the shown query and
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
credentials or proxy environment. Tool content and model output are rendered as
text, not executable HTML.

The protocol follows the bundled llama.cpp server's
[chat-completion and tool-calling API](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md).
