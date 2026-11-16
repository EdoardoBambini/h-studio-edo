# Chat from another device

On the host computer, open **Settings → hChat → Chat sharing**, enable sharing, then choose **Connection details** to create a pairing code. Keep the desktop app running, or enable **Provider before login** to have the system provider own chat sharing without a desktop session. Scan the QR code on your phone, or open the displayed network address in a browser and enter the code. Choose **LAN** for devices on the same network, or **Remote · Tailscale** for devices elsewhere. No model API configuration or SSH tunnel is needed.

Chat sharing is off by default. Its single switch enables LAN and Tailscale access together. You can also toggle it in Settings. The switch applies immediately; it does not save or discard other pending settings. Chat has its own listener, normally port 8084. A port conflict leaves sharing in its previous state and explains which port is occupied. Some operating systems may ask whether to allow the app through their local-network firewall.

The browser uses the host's conversations, internal/external model choices and agent engine. Models and tools execute on the host. A remote browser can assign chats to projects already on the host, but project names, folders, shared-context settings and deletion are managed on the desktop. The server rejects remote project creation, editing and deletion. New remote conversations start without a project. The browser can start the provider for an internal model, or use an external model while the provider is stopped. Changing the selection does not load a model; sending a message does.

## Remote with Tailscale

While Chat sharing is disabled, its modal contains only a centered enable button, without tabs. Disabling it is available only in Settings → Chat sharing and turns both routes off together. Once enabled, the modal shows LAN and Tailscale tabs with their respective addresses, pairing and devices. Opening the Tailscale tab only checks its status. Installation and sign-in start only when the user selects the setup action in Chat sharing or **Home → API access**.

The Remote tab uses the same Tailscale setup block as API access. Installation, sign-in and connection guidance adapts to the host state; instructions for the **other device** appear only after the connection is ready. A setup failure restores the normal block and shows a toast, without replacing it with an error card. The Remote tab checks the live system daemon, the current node and its assigned
IPv4 address. The explicit setup action installs the daemon if necessary and
continues with browser sign-in. macOS uses the bundled `tailscaled` system daemon;
Linux uses the distribution's service; Windows uses the service from the signed
official MSI, configured for unattended operation without starting its GUI.
An existing working system daemon is reused. Setup requests OS authorization
when needed; simply opening the modal never installs or signs in.
The app detects completion and updates the address without another button.
Install Tailscale on the other device and sign in to the same tailnet.

Enable remote chat, then create a pairing link. Its QR/address uses the host's Tailscale IPv4 and chat port. The phone must have Tailscale connected before opening the link. HTTP runs inside Tailscale's encrypted private network; there is no public listener, domain, certificate import or router forwarding. Public peers remain rejected, and tailnet peers are accepted only while Tailscale chat is enabled and the host has an assigned overlay address. Pairing codes, device registrations and authentication are bound to LAN or Tailscale separately. A credential issued for one route cannot authenticate on the other. Each modal tab lists only that route’s devices. Disabling Chat sharing stops the listener and disconnects existing streams on both routes.

API access and Chat sharing reuse the same Tailscale installation and sign-in. Setting up Tailscale in either area updates the other automatically, but enabling browser chat remains separate from configuring a remote inference harness. API access uses a normal SSH tunnel over Tailscale; browser chat does not require that tunnel.

Chat sharing setup does not enable SSH. API access can separately offer an explicit Tailscale SSH action on supported hosts. Neither flow advertises subnet routes, chooses an exit node, resets existing Tailscale preferences or alters tailnet access policies. A policy or host firewall can still block the connection. See [Tailscale installation](https://tailscale.com/docs/install) and [the up command](https://tailscale.com/docs/reference/tailscale-cli/up).

## Permissions and pairing

A paired browser can read and manage conversations, select models, assign chats to existing projects, send messages and respond to approval requests. Global chat instructions and enabled tools are configured in the host’s Settings. It has the same chat permissions as the desktop: **Ask for approval** and **Full access** keep their existing rules. Pair only devices you trust with those actions and the host's files. Pairing does not turn on Full access.

Web links keep their inline icon and styling. Host paths, app pages and other
host references remain plain text in Chat sharing; they cannot open host files
or settings from the shared browser. Attachments already in the conversation
retain their existing preview and download controls. Rendering a response does
not follow its links or read linked files.

Codes last five minutes, work once and stop accepting guesses after ten failed attempts. A pairing link keeps the code in its URL fragment, which the browser immediately removes. The browser remembers its device session for up to 90 days using an HTTP-only, same-site cookie. The host stores a hash of the credential in private user storage. You can revoke individual devices in **Chat sharing**; re-opening the page then requires a fresh code.

LAN chat uses HTTP. Pairing restricts access, but does not encrypt traffic on the network. Use a trusted private network. Do not forward this port on a router or place it behind an internet-facing reverse proxy. The listener rejects public peers, unrelated subnets, foreign origins and arbitrary DNS hostnames. It is separate from the inference API connections in **API access**. No public gateway is enabled.

Remote chat exposes a fixed set of chat operations. It cannot change app settings, install services, grant OS administration privileges, or manage model downloads. Paired devices can start and stop inference; stopping a provider with a ready model requires confirmation and interrupts its active generations.

On touch devices, tap context usage or a disabled control’s explanation to open its tooltip; tap again or elsewhere to close it. The chat tracks the visual viewport, including keyboard resizing and panning, while keeping document scrolling disabled.

## Disconnecting and closing the app

Closing a browser does not cancel work. Reconnect to recover the saved conversation and live updates, including pending approvals. Changing a sharing route disconnects current streams and invalidates unused pairing links; paired-device registrations remain available when you turn it back on.

Without **Provider before login**, the desktop app owns sharing. It continues while the app is kept in the system tray and stops when you quit the app. **Open the app at login** starts sharing after the desktop login; **Start the provider with the app** also starts internal inference. Neither setting starts the desktop app before login.

With **Provider before login**, the existing system provider also owns the agent and chat listener. Enabled sharing starts from the same saved configuration before the desktop app opens. Previously paired devices retain their credentials; no new pairing is needed after a restart. Opening the desktop app connects its chat controls and event stream to that existing owner, rather than starting a second chat listener or a separate conversation store. Changing back to desktop startup reloads conversations, saved external providers and device registrations from the service's latest files.

The listener can start before a network address is assigned. It refreshes local and Tailscale interfaces as networking becomes available; it does not initiate a fresh installation or login during boot. The other device must also be connected to Tailscale. Tailscale authentication, host firewall rules and access policies must already allow the connection. When Tailscale needs system setup for access before login, the app offers that setup explicitly. Opening the page, checking status or booting the machine never starts an installer or login flow.

Tailscale runs as a persistent system daemon on all supported desktop platforms.
Before-login setup verifies its startup and, on Windows, unattended mode. A native
SSH service is retained only when remote harness access is configured and that
server is already active; Tailscale SSH needs no extra OpenSSH service. Status
checks and boot never launch an installer or a fresh sign-in.
On macOS, system setup uses the bundled verified CLI and daemon. It requests one
administrator authorization for installation and operator setup, then opens
browser sign-in. No Homebrew, Go installation or terminal setup is required.
Failed installation/sign-in restores the previous network setup.

The first switch from the macOS GUI connection to the system component may register a new Tailscale device and change its IP. Use the new address and create a fresh browser pairing if needed; saved conversations remain on the host. Once the system component is connected, later boots reuse that profile and node identity, so normal restarts do not require another sign-in or pairing. An existing supported system daemon can be reused without replacing its profile.

Quitting the desktop app does not shut down a before-login owner. **Stop provider** stops internal inference while the service keeps the agent, chat listener and local controls available; external models remain usable in remote chat. Turning off Chat sharing closes its listener. Disabling before-login mode, uninstalling the service or installing an app update shuts down the service owner as required. In ordinary desktop mode, quitting the app still closes its chat sharing.

Tools execute under the current owner's OS identity. A system service has only the file and network permissions granted to that identity; enabling before-login operation does not grant unrestricted access to another account's files. Locked encrypted home directories, removable model disks or network credentials unavailable before login can still delay or prevent access. Whole-disk encryption must be unlocked before the operating system and its services can boot.

## Source builds

`npm start` builds the dedicated chat frontend before launching the desktop app. `npm run build` also produces `dist-chat`, which the native bundler includes as a resource. The phone receives this built, chat-only interface; the development Vite server stays on loopback. On Apple Silicon, `npm start` and `npm run runtime:prepare` also prepare the pinned Tailscale CLI/daemon resources when missing. The build script downloads a checksum-verified local Go toolchain into the ignored build cache; it does not install Go or a service on the developer's machine. Release apps already contain these resources.

## Unavailable resources

The before-login switch shows detected startup limitations such as FileVault or
a home folder activated at login. An unlocked encrypted disk does not block a
working chat. The app does not disable encryption or perform an automatic unlock.

If chat storage becomes inaccessible, a paired browser shows the host name,
explanation and a relevant official guide when one is available. It checks again
and returns to chat after access is restored. A missing individual model stays
an error for that model and in the attempted chat send; other models remain
selectable.

If the encrypted volume prevents the provider itself from starting, it cannot
serve this page or explain the cause to a browser. Review the startup limitation
on the host before relying on unattended access after a restart.

## Chat controls

The remote page has floating sidebar, session status and new-chat controls.
Its model selector groups internal profiles under the host device's name.
On small screens the sidebar fills the screen and model, approval and tool
controls use square icon buttons. Text inputs retain a 16px minimum on touch
screens to avoid focus zoom; desktop inputs use the regular app typography.
The composer keeps the host provider's status control visible for internal
models. A stop confirmation names the host and ready model before stopping it.
