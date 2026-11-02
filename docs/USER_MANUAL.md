# hStudio user manual

hStudio runs language models on your computer and makes them available to its
chat or to an external harness such as OpenCode or Pi. The inference engine is
included in the installed app; you supply the model files.

## Contents

- [First conversation](#first-conversation)
- [Finding and managing models](#finding-and-managing-models)
- [API profiles and inference settings](#api-profiles-and-inference-settings)
- [Using the chat](#using-the-chat)
- [Tools, permissions and skills](#tools-permissions-and-skills)
- [Context and token usage](#context-and-token-usage)
- [Connecting a harness](#connecting-a-harness)
- [Chat from another device](#chat-from-another-device)
- [Startup and closing the app](#startup-and-closing-the-app)
- [Performance and memory](#performance-and-memory)
- [Updates and data](#updates-and-data)
- [Troubleshooting](#troubleshooting)

## First conversation

1. Install and open hStudio. No separate llama.cpp installation is needed.
2. Open **Store**, search for a model and download a complete GGUF file suited
   to your computer. If you already have GGUF files, add their folder in **Models**.
3. In **API access → API profiles**, create a profile, choose the downloaded model
   and enable the profile. Give it an alias you can recognize.
4. Start the provider using its status button in the top bar.
5. Open **Chat**, select the profile and send a message.

The first message loads the model. Starting the provider, selecting a profile
or opening an existing chat does not load model weights. The status shows model
loading and the loaded model's name. A later request using another profile can
unload the current model and load the requested one. Selecting a model or opening
a conversation does not load it. When a sent message wakes a model, the chat
shows **Loading model name**, then **model name ready**. The same status is
available for external hStudio providers that advertise model-loading support.

The left navigation opens **Home**, **Chat**, **Models**, **Store**,
**API access** and **Activity**. **Settings**, updates when available, and this
manual are at the bottom. Home shows status and resources; Activity contains
inference activity and logs.

In **Settings → General**, choose the **Start page** shown when you open hStudio
(Home by default) and the **Theme**: Auto follows the device's appearance,
or choose Light or Dark. Appearance changes are previewed immediately; save to
keep them, or cancel to return to the saved settings. Shared chats follow an
explicit Light/Dark preference; Auto follows the remote device's appearance.

## Finding and managing models

**Store** searches public Hugging Face GGUF repositories as you type. Open a
result to compare its downloadable files. Quantizations are different encodings
of the same model: smaller files usually need less weight memory, with a possible
quality trade-off. File size alone does not tell you how much memory inference
will need.

The app inspects model headers to estimate weights, context cache and working
memory. An incomplete estimate means required information is unavailable, not
that the missing part costs no memory. Fit guidance does not predict response
quality or generation speed. Models also need support from the bundled engine.

Downloads can be paused and resumed in the same download entry. The app keeps
partial-download information across restarts; resume an unfinished item from its
entry. An installed file is marked in Store and cannot be downloaded twice.
If you delete it, it can be downloaded again. Public gated repositories requiring
sign-in or acceptance are not supported by the built-in downloader.

To use files you already have, add their containing folder in **Models → Model
folders**. You can include another app's download folder, such as LM Studio's.
Scanning does not copy or move files. Complete split GGUF models need all their
shards together; individual shard downloads are not offered.

Open a model's information arrow for its path, metadata and **Delete model**.
Deletion permanently removes the model files and profiles that reference them,
including draft references. Review the confirmation. An idle model is unloaded
before deletion; wait for any affected generation, loading or unloading to finish.
Unrelated models can keep working.
Removing a folder from scanning is the way to hide its models without deleting
their files.

## API profiles and inference settings

A **model** is a file. An **API profile** gives that model an API alias and a set
of inference settings. Enabled profiles are the entries shown to harnesses and
the internal chat. One file can have several profiles without duplicating weights.

Create a profile from **API access → API profiles** or a model's **+ Add profile** action.
Choose its model, alias and settings, then enable it. Edit the profile when you
want to change its context, sampling or draft settings.

You can add profiles while the provider is online. Editing an idle loaded
profile unloads it; it loads again when a message uses it. Changes affecting an
active generation or a model loading/unloading remain disabled until it finishes.
Profile names, disabled profiles and unrelated files remain manageable.

- **Context:** the app starts with a 32,768-token default. New profiles use
  **Provider default**, capped at a known smaller model limit. **Model limit** uses
  that model's declared maximum. A larger context requires more memory; it does
  not automatically improve short answers.
- **Sampling:** **Model default** keeps available model defaults and engine
  fallbacks. Turn it off to customize values. Higher randomness is not always
  better; follow the publisher's recommendations when supplied.
- **Reasoning:** supported effort choices come from recognized model metadata
  and templates. An effort in the profile is a fallback; a supporting harness
  can choose it for each request. Missing choices are not invented.
- **Draft model:** a compatible helper can accelerate supported speculative
  decoding. Select the main profile in your harness, not the helper. Main and
  draft files can live in different scanned folders.

The app keeps one main profile resident at a time. After inactivity, it unloads
model weights while leaving the provider online. **Settings → Provider defaults
→ Unload idle models** changes that timeout; **Never** disables it. Prompt
processing, reasoning and generation count as active work, even without visible
output.

Provider defaults follow the same rules for profiles that inherit them. Memory
limits update without restarting the provider; settings that would immediately
stop it are rejected. Changing the local API port or GPU runtime requires stopping
an engine, but is allowed while the provider has an empty catalog.

## Using the chat

The composer is available before a conversation exists. Send a first message
to create one. Model selection belongs to that conversation and can be changed
between turns.

The selector groups the app's profiles under the device’s name and saved connections
under **remote**. **Download model** opens Store. **Add model** connects an
OpenAI-compatible server using its base URL, exact model ID and credentials if
required. When the server exposes metadata for that ID, hStudio imports supported
context and reasoning information. Only that model is added. Click a model's
name to select it, or choose a reasoning level when available. Use the settings
button beside an external model to edit its connection or delete it.

Internal models need the provider running. External models work while the local
provider is stopped. Changing to an external model sends the conversation's
retained context and enabled tool definitions to that endpoint on the next turn.
Tools still run on the computer hosting this chat.

**Add project** sets the working folder for file edits and terminal commands.
You can change or remove it between turns. **Tools** controls available
capabilities and the chat's system prompt. The default prompt is shown in the
field; saving it empty sends no system prompt.

Responses render Markdown and highlighted code. Expand work, reasoning and tool
rows to inspect the steps and results. **Stop** interrupts the active turn;
interruptions and errors appear in its work flow. Right-click a conversation in
the sidebar to rename it or permanently delete it. Delete has no undo.

## Tools, permissions and skills

File reading, writing, terminal and internet tools are enabled by default and
can be changed in **Tools**. Disabled tools stay unavailable in both permission
modes.

| Permission mode | Behavior |
| --- | --- |
| **Ask for approval** | Reads use your OS permissions. File changes inside the selected project are allowed; external file changes ask. Project terminal commands run without prompts only when confined by a supported sandbox. Broader commands ask. Every web query or page request asks. |
| **Full access** | Enabled tools can read, write, execute commands and access the internet without approval prompts, within the account's OS permissions. |

Full access does not grant administrator privileges. Review the selected
project and mode before working with important files. An unavailable terminal
sandbox causes an approval request rather than silently removing confinement.

**Skills** are optional instructions for tasks such as debugging, research or
code review. hStudio discovers the project's `.agents/skills`, its own skills
folder and folders added in Tools. Each skill uses a `SKILL.md` file. The app
adds the skill index first and loads a skill's instructions only when needed;
loading a skill does not grant extra permissions.

Web tools need internet access and use a search service separately from the
model. The default search service receives the search query; a custom SearXNG
HTTPS address can be set in Tools. A model's local inference endpoint alone
does not give an external harness web or file tools; that harness supplies them.

## Context and token usage

Context is the working space available to a model request. Instructions,
conversation, tool results, reasoning and the generated response share it.
The composer ring shows current context use; hover it, or tap it on touch
devices, for details. Counts may be estimated before a request or when an
external provider does not support exact counting.

The Tools panel estimates how much instructions, tools and skills add to a
request. Enabling or inspecting them does not load a model. Reported token
usage measures requests actually processed; a conversation's cumulative usage
can exceed its context size because the same retained input can be sent in
several requests. Cached input is included in input, not added again.

When a known context budget fills, hStudio automatically summarizes earlier
working context and continues the task. Compaction can occur before a request
or while the agent is working. It takes an additional model request and may
take a few minutes. The full transcript remains visible; the summary replaces
working input, not saved history. If the provider's context size is unknown,
set it for the external model so hStudio can budget and compact it correctly.

## Connecting a harness

**API access** manages API profiles and their harness connections. It does not share the
chat interface. Choose where the harness runs and follow the numbered setup
and **Use these settings on the client** instructions.

| Connection | Use |
| --- | --- |
| **This computer** | A harness on this computer. The default URL is `http://127.0.0.1:8082/v1`; use `local` if the harness requires an API key. |
| **Same network** | A harness on a trusted private LAN. Enable LAN access, use the displayed host address and port, then create a named API key. HTTP is not encrypted. |
| **Anywhere** | A harness elsewhere. Connect both devices to Tailscale, use the host's SSH service and run the generated tunnel command on the client. Traffic is encrypted; no router forwarding or public domain is needed. |

For LAN, copy an API key when creating or rotating it; it is not shown again.
Delete a key to revoke it. The SSH route authenticates through SSH and needs
no additional hStudio key. hStudio reuses an existing SSH service at the current
Tailscale address; each client opens its own forwarding session. Follow the
host-key verification instructions before accepting a first connection.

If no SSH service is available, the setup action uses built-in **Tailscale SSH**
on Linux and macOS with the system Tailscale daemon. Its access is limited to
Tailscale and controlled by the tailnet's SSH rules. On Windows, setup uses
OpenSSH with an app-created firewall rule limited to Tailscale. An existing
user-managed SSH server or firewall configuration is preserved; if it also
allows LAN access, hStudio does not silently remove that access.

The host address, SSH username and server port can be edited before SSH setup.
Use the existing server's port if it differs from 22. The client tunnel port and
optional private-key path belong to the generated client command.

Keep the SSH terminal open while the harness uses the tunnel. The displayed
loopback address is on the client computer. A host restart can end the tunnel;
run its command again. Tailscale and the host's SSH policy/firewall must allow
the client. hStudio does not reset existing tailnet policy. When using Tailscale
SSH, that policy must permit the selected account and forwarding. An existing
OpenSSH server must permit forwarding in its own configuration.

Client instructions include fields to copy for compatible harnesses and JSON
exports where supported. Use an enabled profile's alias as the model ID, not
the GGUF filename. A credential-only provider connection may still need the
model configuration imported in the harness.

## Chat from another device

Use **Chat → Chat sharing** for a browser on a phone, tablet or another
computer. This shares the host's conversations and tools. It is independent
of API access and needs no SSH tunnel.

1. Enable **Chat sharing**. Its single setting enables LAN and Tailscale routes.
2. Choose **LAN** for the same trusted network, or **Remote · Tailscale** for
   another network.
3. For Tailscale, use its explicit setup action if necessary. Install and sign
   in to Tailscale on the other device too. Status checks and setup continuation
   are automatic; opening the modal does not start installation or login.
4. Create a pairing code. Scan the QR code or open the displayed URL on the
   other device, then complete pairing.

Pairing codes expire after five minutes and work once. LAN and Tailscale have
separate paired-device lists. Revoke a device in its route's list to remove
access. The browser remembers a successful pairing for up to 90 days.

A paired device can use the host's chat, models and tools, including approval
responses. Pair trusted devices only. The desktop-selected project is read-only
in the browser: projects cannot be added, changed or removed remotely. File and
terminal actions still execute on the host under the selected permission mode.

LAN chat uses HTTP on a trusted private network. Tailscale carries remote chat
inside its encrypted network. Do not forward the chat port on your router.
Turn sharing off in **Settings → Chat sharing**. Closing the browser does not
cancel an active task; reconnect to see its progress.

## Startup and closing the app

**Settings → Desktop startup** controls how the provider becomes available:

- **Open the app at login:** opens the desktop app after you sign in.
- **Start in the system tray:** starts that login app without its main window.
- **Start provider with app:** starts the provider whenever you open hStudio.
- **Keep running when the window closes:** closing the window leaves the app
  in the tray. This is off by default. **Quit hStudio** exits it.
- **Provider before login:** installs a native system service so the provider
  and configured sharing can work before desktop login. It is off by default.

Stop the provider before changing before-login mode. That switch applies
immediately and asks for OS authorization when installation/removal requires
it. While enabled, the other startup choices are on and locked. Turning it off
removes the system integration, restores your prior choices and retains models,
conversations and settings. Ordinary Start/Stop does not reinstall the service
or ask for administrator approval.

Before-login remote access also requires Tailscale and SSH to be available then;
use the dependency setup offered by the app. Encrypted disks still need their
normal boot unlock, and model files must be accessible to the background provider.
Detected startup limitations appear under the before-login switch. See
[startup and resource access](STARTUP_ACCESS.md) for the OS-specific cases.
With **Provider before login**, the system service keeps the chat available
even when internal inference is stopped or the desktop app is closed. **Stop
provider** unloads internal inference; remote chat can still use external
models. Turning off Chat sharing closes sharing. Disabling before-login mode,
uninstalling its service or installing an app update stops that service owner.
Without before-login mode, quitting the desktop app closes its chat sharing.

Other settings remain drafts until **Save changes**. **Cancel** discards them.
Leaving Settings with unsaved changes asks whether to save or discard.

## Performance and memory

Home shows CPU/GPU activity, generation speed and memory. Dedicated-GPU systems
have separate GPU VRAM and RAM bars. Unified-memory systems show one shared
pool. Sensor availability depends on the OS and graphics driver; a dash means
there is no usable reading. Where supported, the power-reading eye button
offers one-time OS authorization.

Memory requirements include model weights, context cache and working buffers.
Larger context and additional draft/vision models can increase requirements.
A model's disk size is not its runtime allocation.

**Settings → Memory protection** provides reserves and limits. A reserve leaves
a free-memory margin; a limit stops the provider if measured usage crosses its
budget. **Auto** calculates them from detected capacity. Protection samples
usage; it is not a hard OS allocation cap. If it stops the provider, use a
lighter model, reduce context or adjust the thresholds, then explicitly start
the provider again. Dismissing the notice does not restart it.

If generation is slow, check Activity for CPU fallback and loading errors.
Windows/Linux need a supported Vulkan graphics driver for acceleration;
macOS uses Metal. The app does not install GPU drivers. A smaller model or
context can help when the working set exceeds available fast memory.

## Updates and data

Installed builds check for newer stable releases. An update button appears
above Settings when one is available for the package. Download it, then choose
**Restart and install**. The app verifies its signature and preserves model
files, conversations and preferences. Source/development launches do not offer
app updates. Update checks use the app's published release channel.

Back up model files and the app's data together when moving computers. Model
folders can be outside the app-data folder, so copying preferences alone does
not copy models. Keep credentials private. Deleting a chat or model in hStudio
does not erase copies held by an external backup system.

## Troubleshooting

| Problem | Check |
| --- | --- |
| No internal models in the chat or harness | Check the model folder and create/enable an API profile. Refresh or import the harness's generated model configuration. |
| Model loads only when sending | Expected: selection and chat opening do not load models. |
| Model unloads while provider stays online | Check the idle timeout. Active reasoning and generation are not idle. |
| Model fails to load or memory protection stops it | Read Activity, reduce context or select a smaller model, then start again. |
| Port already in use | Close the previous app/provider or choose an unused port in API access. Do not start two providers against the same port. |
| Tool-call tags appear as text | The model/template may not support structured tool calls. Read the saved compatibility error and use a compatible model. |
| Context or reasoning choices are missing | The model/server may not publish enough metadata. Set an external context manually; unsupported reasoning choices are not guessed. |
| Remote URL is unreachable | Check both devices are online, on the selected network/tailnet, and use the current displayed address. Check firewall/tailnet policy. A local status check cannot prove reachability from the client. |
| Tailscale was replaced or changed mode | Connect the currently intended Tailscale daemon, then use its current address. Old device addresses and browser origins can require a new tunnel or pairing. |
| Remote chat stops after quitting | Keep the desktop app running/in the tray, or configure Provider before login and its network dependencies. |

For a bug report, include the app version, OS, GPU/driver, steps to reproduce
and the relevant Activity error. Remove API keys, pairing links, private prompts
and file contents from diagnostics before sharing them.
