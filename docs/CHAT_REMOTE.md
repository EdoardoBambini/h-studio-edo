# Chat from another device

Keep Llama Deck open on the host computer. In **Agent**, choose **Chat remotely**, enable sharing and create a pairing code. Scan the QR code on your phone, or open the displayed network address in a browser and enter the code. Choose **LAN** for devices on the same network, or **Remote · Tailscale** for devices elsewhere. No model API configuration or SSH tunnel is needed.

Chat remotely is off by default. Its single switch enables LAN and Tailscale access together. You can also toggle it in Settings. The switch applies immediately; it does not save or discard other pending settings. Chat has its own listener, normally port 8084. A port conflict leaves sharing in its previous state and explains which port is occupied. Some operating systems may ask whether to allow the app through their local-network firewall.

The browser uses the host's conversations, internal/external model choices and agent engine. Models and tools execute on the host. The project assigned on the desktop is shown read-only. Projects cannot be added, changed or removed from a remote browser; the server rejects those operations as well. New remote conversations start without a project. The browser can start the provider for an internal model, or use an external model while the provider is stopped. Changing the selection does not load a model; sending a message does.

## Remote with Tailscale

While Chat remotely is disabled, its modal contains only a centered enable button, without tabs. Disabling it is available only in Settings → Chat remotely and turns both routes off together. Once enabled, the modal shows LAN and Tailscale tabs with their respective addresses, pairing and devices. Opening the Tailscale tab only checks its status. Install/login starts only when the user selects Install and connect Tailscale or Connect Tailscale.

The Remote tab checks the installed Tailscale client, backend state and assigned IPv4 address. The explicit setup action starts installation if needed, then login automatically. Install Tailscale on the other device, sign in to the same tailnet, and connect. The app can install signed Tailscale packages from its official repository on Ubuntu/Debian/Fedora or the Arch package manager, and use the official WinGet package on Windows. System installation requests administrator permission. On macOS the app downloads the stable package from the official feed, verifies its Tailscale installer signature and macOS assessment, and opens Installer. Approve the installer and network-extension prompts; login continues automatically once installed. If WinGet is unavailable, Windows opens the official download page as well. The app polls chat and Tailscale status separately with one status poll at a time, also refreshing on focus/visibility changes. Installer completion resumes login without another button, and successful login updates addresses automatically. IPv4 detection uses both top-level and Self addresses from the CLI JSON. The app opens the login URL when the CLI provides it. Linux setup can request elevation for the fixed `tailscale up` operation when required; it does not grant ongoing administrative rights to Llama Deck.

Enable remote chat, then create a pairing link. Its QR/address uses the host's Tailscale IPv4 and chat port. The phone must have Tailscale connected before opening the link. HTTP runs inside Tailscale's encrypted private network; there is no public listener, domain, certificate import or router forwarding. Public peers remain rejected, and tailnet peers are accepted only while Tailscale chat is enabled and the host has an assigned overlay address. Pairing codes, device registrations and authentication are bound to LAN or Tailscale separately. A credential issued for one route cannot authenticate on the other. Each modal tab lists only that route’s devices. Older registrations lack route information and require one fresh pairing; their route is never guessed. Conversations are unaffected. Disabling Chat remotely stops the listener and disconnects existing streams on both routes.

The app does not enable Tailscale SSH, advertise subnet routes, choose an exit node, reset existing Tailscale preferences or alter tailnet access policies. A policy or host firewall can still block the connection. See [Tailscale installation](https://tailscale.com/docs/install) and [the up command](https://tailscale.com/docs/reference/tailscale-cli/up).

## Permissions and pairing

A paired browser can read and manage conversations, select models, configure chat tools, send messages and respond to approval requests. It has the same chat permissions as the desktop: **Ask for approval** and **Full access** keep their existing rules. Pair only devices you trust with those actions and the host's files. Pairing does not turn on Full access.

Codes last five minutes, work once and stop accepting guesses after ten failed attempts. A pairing link keeps the code in its URL fragment, which the browser immediately removes. The browser remembers its device session for up to 90 days using an HTTP-only, same-site cookie. The host stores a hash of the credential in private user storage. You can revoke individual devices in **Chat remotely**; re-opening the page then requires a fresh code.

LAN chat uses HTTP. Pairing restricts access, but does not encrypt traffic on the network. Use a trusted private network. Do not forward this port on a router or place it behind an internet-facing reverse proxy. The listener rejects public peers, unrelated subnets, foreign origins and arbitrary DNS hostnames. It is separate from the HTTPS/model API connections in **Connect** and is never attached to their public gateway.

Remote chat exposes a fixed set of chat operations. It cannot change app settings, install services, grant OS administration privileges, manage model downloads or stop the provider.

On touch devices, tap context usage or a disabled control’s explanation to open its tooltip; tap again or elsewhere to close it. The chat tracks the visual viewport, including keyboard resizing and panning, while keeping document scrolling disabled.

## Disconnecting and closing the app

Closing a browser does not cancel work. Reconnect to recover the saved conversation and live updates, including pending approvals. Changing a sharing route disconnects current streams and invalidates unused pairing links; paired-device registrations remain available when you turn it back on.

The desktop app owns sharing. It continues while the app is kept in the system tray, and stops when you quit the app. **Provider before login** does not start remote chat. Browser access therefore does not expose desktop tools from a service account or require a separate background chat service.

## Source builds

`npm start` builds the dedicated chat frontend before launching the desktop app. `npm run build` also produces `dist-chat`, which the native bundler includes as a resource. The phone receives this built, chat-only interface; the development Vite server stays on loopback.
