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
or unsent text. Changing a project updates subsequent file-tool scope; earlier
messages remain history, not permission to access the previous project.

Each session can enable:

- **Read project:** list, search and read bounded text from the selected folder.
- **Edit files:** write or replace exact text with overwrite protection.
- **Terminal:** execute a command with a bounded timeout and
  captured output. Cancellation also terminates command descendants.
- **Internet:** search the web, fetch public HTTPS pages and search Wikipedia.
  General search uses Exa's
  anonymous hosted MCP endpoint, or an optional user-supplied SearXNG HTTPS server
  with JSON search enabled.
- **Skills:** advertise a small index and load a relevant skill's body only when
  the model calls `load_skill`.

Editing, terminal, internet and skills start off. Project file tools are scoped
to the selected directory, reject traversal and symlinks, and exclude common
credential files and generated folders. The terminal is **not a security
sandbox**: commands run as the signed-in user and can access that user's
files and network.

New chats and older saved chats without a permission mode default to **Ask for approval**: writes, edits, commands
and outbound internet requests wait for approval of their exact payload. Choose
**Full access** in the composer and confirm once to run enabled tools without
these prompts in that chat. Tools that are off remain off; paths, time/output
limits, overwrite checks and cancellation still apply. This does not elevate the
app's OS privileges or install a service. Changing mode requires an idle turn.
Review the exact payload in Ask mode. Denial becomes a tool result; it is not a
success. A tool-step limit stops unbounded agent loops.

Native tool calling depends on the model's chat template. A known template
without tools can still chat with tools disabled. Unknown support is not
invented. The app's detected effort levels appear in the session's reasoning
selector; otherwise it uses the profile/model default.

## Skills

Built-in skills cover code review, debugging and research. Additional skills use
the [Agent Skills format](https://agentskills.io/specification): a named directory
with `SKILL.md` frontmatter (`name`, `description`) and optional supporting files.
The app discovers the project's `.agents/skills`, its own `agent/skills` folder,
and explicitly selected folders. Add or remove folders in the session's Tools
panel. Skill bodies do not enter the prompt until requested. Loading a skill does
not bypass the session's file, network or command approval rules.

## Prompt weight and context

The core instruction is deliberately short. Tool schemas are included only when
their features are enabled and applicable. Project content and entire skill
manuals are not injected at session creation. Completed-turn reasoning remains
visible in history but is omitted from subsequent user turns; reasoning needed
by an unfinished tool loop is retained.

The Tools panel estimates the added core instructions, tool definitions and skill
index, including a cost next to each feature and the cost of loading each skill.
These are estimates derived from the actual serialized UTF-8 payload (bytes / 3,
rounded up), **not the model tokenizer**. Chat-template formatting and model
tokenization vary. Disabling features updates the request and its estimate; it
does not erase messages or tool results already in the conversation. Text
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
results. Ask mode requires approval of the query; Full access authorizes enabled
internet tools for that chat. This uses a hosted search
provider, while inference stays on your runner. It receives the shown query and
your public IP, not the full conversation. Review queries for private information;
the app does not automatically attach project files. Search highlights
keep returned context small; page reading is a separate approved operation.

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
