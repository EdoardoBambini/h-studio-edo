# Chat integrations

**Extensions → Plugins** manages tools and skill packages for hStudio’s chat.
It is separate from **Home → API access**, which exposes model profiles to an external
harness. An external harness manages its own MCP connections and permissions.

## Connect a tool server

Search an enabled marketplace, including the official MCP Registry, or choose
**Plugins → Add → Custom MCP server** to add a connection yourself. Registry records prefill setup; they do not authorize a
server or certify its behavior.

- **Local process (stdio):** review the executable, arguments and working folder,
  then approve the command. Environment variable values are kept in private host
  storage and are not returned to the chat or connection list.
- **Remote server:** use a complete HTTPS MCP URL. Plain HTTP is accepted only on
  loopback for a server on the same computer. Supply a bearer token or custom
  headers if the service requires them. A failed authentication check offers
  browser sign-in when the server supports MCP OAuth.

Use **Save and check** to save the reviewed configuration and contact the server.
A ready connection has completed protocol initialization and tool discovery.
Disabling a connection prevents new tool use; removing it deletes its saved
credentials and pending sign-in. Changing the destination does not silently
forward old credentials to another server.

Public plugin connections keep their reviewed server URL, executable and package
identity fixed. Open the connection's details and choose **Credentials** to supply
a bearer token or values for the environment variables and headers declared by
the package. Stored values are never displayed: leave a field blank to keep it,
or select its clear/remove option to erase it. **Save and check** contacts an
enabled connection after saving; a disabled connection stays disabled. This form
cannot add undeclared variables or headers. Use a reviewed custom connection for
a recipe that requires different configuration.

For OAuth, hStudio opens your browser and uses a short-lived loopback callback
with PKCE, state and issuer checks. Authorization is granted by the service;
hStudio cannot grant itself access to an account. Some services require their
own registered client ID or do not support interactive OAuth. A bearer token
remains available for those services. Tokens and refresh data stay in private
host storage; sign-in status updates automatically after the callback.

## Local installation

Reviewed `npx` recipes and portable `node` server commands use the private
Node.js/npm runtime. Package
installation scripts are disabled. A server requiring native installation
scripts or another runtime needs its documented setup; a connection check
reports failure rather than marking it ready. Custom executable recipes use the
executable configured by the user.

Installing or displaying an integration does not load a model. Enabled MCP
servers connect on a connection check or when a chat first needs their tools.
Local server processes belong to the active hStudio owner and are stopped on
application exit or ownership handoff. In before-login mode, the provider owner
uses the same saved connections; files, runtime and credentials must be
accessible to that OS account.

## Agent discovery and permissions

Integration discovery is enabled by default. **Settings → hChat → Tools**
controls Plugins and Skills for all conversations and shows their estimated
request overhead. Changes apply to subsequent turns; approval mode remains
per-conversation. The model first sees a few fixed tools
for searching configured/catalog integrations, discovering tools, requesting
setup and calling a selected tool. Complete server catalogs are not added to
every model request. Tool definitions are retrieved in bounded pages when needed.

In **Ask for approval**, MCP tool execution requires approval. Server hints such
as `readOnlyHint` do not bypass this check. **Full access** allows calls through
already enabled, authorized connections. Both modes require explicit review for
new integration setup and account authorization. The agent can request setup;
it cannot write credentials or run an installer through an MCP setup tool.
After setup is actually ready, the waiting task can continue with that connection.

Remote browser chats can use integrations already authorized on the host.
Installing, editing connections, changing credentials and importing skills are
performed in the desktop app on that host.

## Skills

A skill is a folder containing `SKILL.md` with `name` and `description`
frontmatter, plus optional supporting files. **Skills → Add → Import skill** copies a reviewed
package into hStudio's private skills folder. Importing does not execute its
scripts or add OS permissions. Built-in skills cannot be removed here.

The agent sees a compact metadata index and loads instructions only when needed.
Large libraries can be searched without placing every skill body in the prompt.
A skill does not connect an account or create tools on its own; its instructions
use capabilities already available to the chat. Tool results and loaded skill
instructions count toward context use. The global Tools settings determine
whether Skills and Plugins are available on the next turn in every chat.

## Protocol and validation

The MCP client uses the official Rust SDK, supports stdio and Streamable HTTP,
and negotiates a mutually supported protocol version. HTTP JSON and SSE results
are bounded; discovery is paginated, execution is cancellable, and local child
processes are isolated in an owned process group or Windows job. Redirects do
not forward connection credentials to a new origin. Server responses remain
untrusted content; requests for client sampling, roots or unrelated server
capabilities are not implicitly granted.

## Catalogs and navigation

Plugins and Skills share the fixed-width **Extensions** sidebar and the global top-bar toggle.
All, Public and Custom filters select source provenance; Skills also includes
System. Installed entries remain manageable in the same catalog. Installed
shortcuts open those same details. Installed cards offer enable/disable and
uninstall actions, and details have an enable switch in the modal header.
Plugin details describe their bundled MCP connections, skills and registered app
dependencies. Hosted app IDs are not interpreted as portable server URLs.
While searching, tabs are hidden and all enabled sources for the current content
type are searched. Clearing the query restores the previous tab.
Searches with one or two characters filter locally; MCP Registry searches begin
at three characters. Add custom marketplaces from the Add menu; see
[marketplace formats and installation rules](MARKETPLACES.md).

Downloads and package installs appear in the global top-bar Downloads panel.
An installed plugin may still require connecting/authenticating its MCP servers.
Completing a package download does not mean an account has been authorized.
Installed plugin and skill details provide an enable switch. Disabling preserves
files, configuration and existing account credentials; it cancels pending sign-in
and withdraws the connection or skill from future agent discovery and calls.

## Catalog controls and metadata

Models, Skills and Plugins use the same search, settings and Add controls.
Import skill is offered only in Skills; Custom MCP server only in Plugins.
Opening or cancelling a custom connection does not change the selected filter.
A newly saved custom connection switches to Custom after it exists, even if its
server still requires sign-in or cannot complete the handshake.

Installed connections and catalog metadata recover automatically after transient
read failures, with bounded backoff and a check when returning to the window.
No automatic check installs packages, imports files, authorizes an account or
loads a model. Authentication and unsupported/configuration errors wait for
user action rather than retrying continuously.

Long plugin descriptions and skill instructions use the same bounded scrollable
reader in details and installation review. Import uses the asynchronous native
folder picker; the selected menu item stays visible and disabled with “Select
folder…” until selection finishes. Cancelling does not import a skill or change
the filter. Model folder actions use the same inline pending convention.

Catalog searches publish each marketplace's results independently, while retaining
configured source order. Errors are reported per source and do not hide results
from others; stale responses from an earlier query or page are discarded.


### Built-in Image generation skill

In the Image generation system skill's details, choose Local or Remote. Local
selects an installed image model configuration by its stable ID, including
configurations not exposed to API clients. Remote uses a complete OpenAI-compatible
image generation endpoint URL, optional model ID and optional private API key.
Blank keys preserve the saved value only for the same full endpoint; changing
the endpoint clears an omitted key. Credentials are never placed in skill bodies
or tool calls. Remote URL results are downloaded only from validated public HTTPS
addresses without forwarding endpoint authorization or cookies.

The skill and global Skills switch gate the tool. Remote requests also honor
the Internet switch and each chat's approval mode. Changing the configuration
loads no model and makes no image request. See [AGENT.md](AGENT.md) for generation,
attachments, cancellation and text/image handoff semantics.
