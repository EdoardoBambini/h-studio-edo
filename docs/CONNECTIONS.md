# Connections

Open **Home → API access** to connect a harness to your models. Choose where the harness runs:

| Card | Subtitle | Harness endpoint | Setup |
| --- | --- | --- | --- |
| **This computer** | Local endpoint | `http://127.0.0.1:<api-port>/v1` | Start the provider. Use `local` if the harness requires an API key. |
| **Same network** | HTTP over LAN | `http://<provider-lan-ip>:8083/v1` | Enable LAN access and create a named API key. Use a trusted network. |
| **Anywhere** | Encrypted SSH over Tailscale | `http://127.0.0.1:18082/v1` on the client | Enable remote connections, connect both devices to Tailscale, then run the generated SSH command. |

The page combines each connection's setup and harness instructions. Per-model settings and optional variants are managed in **Models**. **Advanced settings** contains the local API port and the LAN listen interface. Change the local API port while the provider is stopped. LAN address and port changes save after a short typing pause or when leaving the field. Incomplete or invalid values are not saved, and edits typed during an earlier save are retained for the next save. Validation appears beside the affected field and clears when it changes.

## This computer

The provider binds its private API to loopback. A harness running on the same computer can use it without network sharing. The app exports the actual local API port and all models and variants with API access enabled. Selecting a model API name in a harness determines which model serves its request.

## Same network

LAN sharing is off by default. Enable **Allow LAN connections**, use the detected local address or choose an address assigned to this computer, then create an API key. The default LAN port is `8083`. Disabling sharing hides its setup and harness instructions.

LAN HTTP accepts private peers and inference routes only. It does not encrypt prompts or credentials. Keep this port out of router forwarding and use a trusted private network. The private engine remains bound to loopback.

Keys are named and can be copied only when created or rotated. Only SHA-256 hashes are stored. Rotate a key to get a new secret, or delete it to revoke it. New requests use the updated key list immediately; an already accepted inference stream is not revoked. Keys do not appear in exported configurations.

## Anywhere

Enable **Allow remote connections** to start the loopback-only tunnel endpoint (port `8085` by default). Turning it off closes this endpoint and active streams without stopping the shared Tailscale connection or the OS SSH server. SSH authenticates access; no additional API key is required. SSH and Tailscale checks progressively reveal the remaining setup steps.

Remote access uses Tailscale to reach the host and an SSH tunnel to forward that endpoint. It needs neither a public IP nor a domain, router forwarding or certificate import. Existing OpenSSH or Tailscale SSH services are reused. New setup is tailnet-scoped as described below; tailnet access policies are never changed by hStudio.

1. Use the Tailscale setup action on the host. It installs Tailscale if needed and continues to sign-in. Installation and login begin only after the user chooses the action; status checks and continuation are automatic. API access and Chat sharing share the same system installation and login.
2. Install Tailscale on the client and connect it to the same account/network. Tailnet access rules must allow this client to reach the host.
3. Keep the detected Tailscale address and desktop username, or enter this host’s Tailscale hostname, SSH account and existing server port. These fields remain available before readiness is confirmed. The app verifies that the address identifies this active node and checks the selected port. Reuse the detected server or choose the explicit setup action on port 22 if none is available. Linux and system-daemon macOS use built-in Tailscale SSH; Windows uses OpenSSH with a Tailscale-scoped firewall rule.
4. Copy the generated SSH command to the client terminal. Empty login fields use the detected Tailscale address and signed-in desktop username. Override them if the SSH account differs. The client tunnel settings cover its local port and a private-key path on the client.
5. Keep the terminal open and use the displayed loopback URL in the harness. Stop the tunnel with Ctrl+C.

On Windows, the SSH setup action also creates a firewall rule limited to TCP/22, Tailscale peer addresses and the detected Tailscale adapters. It works even when Windows classifies that adapter as Public. If an app-owned firewall rule needs repair, the page offers **Allow SSH over Tailscale**. Existing user-managed rules are preserved; without an app-owned rule, firewall reachability remains unverified until the client connects. Status checks do not request administrator permission.

The complete command binds the client listener to `127.0.0.1`, fails if its port is occupied, and includes liveness checks. Harness exports use the selected client tunnel port. Verify the host's SSH host-key fingerprint before accepting the first connection. The app does not launch or update tunnels silently and does not store SSH passwords or private-key contents.

Linux first-time setup combines package installation and the Tailscale operator permission in one administrative action so connection can continue without a second elevation. Existing Tailscale connections are reused.

## Startup availability

**Provider before login** starts the provider from its system service and restores enabled LAN sharing before the desktop app opens. The service retries startup failures and refreshes network-dependent listeners when the network becomes available. Model files and storage must be accessible to the service identity; encrypted or disconnected storage still requires its normal OS unlock/mount procedure.

For remote harnesses, SSH and Tailscale must also be available before login. The provider startup setting checks these dependencies and offers any required setup before enabling pre-login operation. Boot itself never starts an installer or an interactive login. The same Tailscale connection is shared with browser chat.

The explicit setup enables configured Linux Tailscale units. When remote harness access is enabled and an existing standard OpenSSH service or socket is already active, its startup is retained even if it uses a custom port. An inactive SSH service is not enabled, and built-in Tailscale SSH needs no separate OpenSSH service. On Windows, setup enables Tailscale **Run unattended** and preserves automatic startup for an already-running configured SSH service. On macOS, **Provider before login** and **Enable access before login** in API access or Chat sharing can set up the bundled system Tailscale component: confirm the change, authorize its launch daemon once and complete sign-in in the browser. The installed app needs no Homebrew, Go or terminal setup. A supported existing system daemon is reused. Setup retains the old GUI profile and restores the prior runtime, state and GUI connection if installation or authentication fails.

The first macOS switch from GUI Tailscale to its system component can register a new tailnet device and change the provider's address. API access refreshes its detected address and generated SSH command; update any client command using the old IP. Browser chat may need a new pairing at the new address. Subsequent boots reuse the saved system profile and node identity.

With only **Open the app at login** and **Start the provider with the app**, sharing starts after the user signs in and the app launches. With **Start the provider with the app** alone, it starts when the user opens the app.

An SSH tunnel runs on the harness device. A host restart can end that client process; reconnect using the generated command or a client-side reconnect mechanism. The host restores its SSH server and inference endpoint, but cannot restart a tunnel process on another device. The client must also be connected to Tailscale. Browser chat uses its own paired connection and needs no SSH tunnel.

## Client setup and exports

Clients request **model API names**, not GGUF filenames. All models and variants with API access enabled are exported together; each retains its own limits and capabilities. New model settings inherit the provider context, initially **Auto**; selecting Model limit requests the model's declared maximum. An unknown maximum remains unknown and numeric context/output limits are omitted. The generic output budget in exports is a client allocation policy, not an output maximum claimed from GGUF metadata.

[OpenCode stable 1.x](https://opencode.ai/docs/providers/#custom-provider) uses `provider.h-studio`, `@ai-sdk/openai-compatible` and `options.baseURL`. For LAN, the primary export uses a key saved through the provider form or `/connect` → Other → `h-studio`; it does not force an environment variable. The advanced export uses `{env:H_STUDIO_API_KEY}` instead. Same-computer and SSH-tunneled endpoints use the dummy key `local` when required by the harness. Connecting credentials alone does not register models and selecting a provider does not switch an existing conversation. Preview OpenCode schemas can differ from stable 1.x.

[Pi](https://github.com/badlogic/pi-mono/blob/main/packages/coding-agent/docs/models.md) uses `~/.pi/agent/models.json`. For LAN, the export uses `$H_STUDIO_API_KEY` interpolation and `authHeader: true`. Same-computer and SSH-tunneled endpoints use `local`. Opening `/model` reloads the catalog. Do not use Pi's separate router-start command: hStudio already owns inference.

Generic OpenAI-compatible harnesses receive field-by-field instructions for the base URL, API key, model ID and Chat Completions protocol. The generated cURL request checks the connection from the client's machine. No client certificate setup is needed for any of these connection modes.

Setup guides and harness instructions share the numbered flow. Nested client steps use their parent number, such as `3.1` and `3.2`, while retaining the selected harness's instructions.

## Security boundaries

The LAN gateway accepts authenticated inference only. Provider settings, model-loading controls, file operations, downloads and administration remain loopback-only. Browser origins are rejected by the LAN gateway. API-key hashes are compared in constant time, and keys are not forwarded to the inference engine.

The generated SSH tunnel forwards the dedicated loopback endpoint; access is authenticated by SSH. The switch controls this app-managed endpoint, not the OS SSH account: trusted users with SSH access can still reach local services according to their OS permissions. Grant SSH access only to trusted accounts. Tailscale and SSH policies, host firewalls and the host's online state still determine reachability; a local status check cannot prove connectivity from another device.

## Chat sharing

Chat sharing shares the desktop chat application and agent, independently of inference API sharing. Open **Settings → hChat → Chat sharing → Connection details** for its pairing/device modal, including while sharing is disabled. The switch in the same settings section controls sharing. API access remains for harnesses using inference APIs. Sharing the Tailscale installation does not link these enable switches: remote harness setup works with Chat sharing disabled. See [CHAT_REMOTE.md](CHAT_REMOTE.md) for browser pairing and lifecycle details.

### Existing SSH and Tailscale-only setup

hStudio reuses the SSH service already available at the active Tailscale address,
including built-in Tailscale SSH. Each client opens its own forwarding session;
it does not need a second server, host account, or separate Tailscale node.
Existing OpenSSH authentication and network permissions are preserved. If that
server was previously reachable on the LAN, using its Tailscale address does not
change the LAN rules.

If no SSH service is found, **Enable Tailscale SSH** enables Tailscale's own SSH
service on Linux and macOS with the system `tailscaled` variant. This action is
explicit: status checks never enable it. The service is reachable only through
Tailscale and uses tailnet SSH access rules. It does not start the OS's general
SSH service or enable macOS Remote Login. macOS GUI-only Tailscale cannot host
Tailscale SSH; the app explains that a system daemon or an existing configured
SSH server is needed. **Provider before login** includes system-daemon setup.

Windows uses OpenSSH because built-in Tailscale SSH cannot be hosted on Windows.
For a fresh installation, hStudio removes the broad default firewall rule
created by that installation and creates a rule for TCP/22 on the Tailscale
adapter from Tailscale addresses only. Explicit repair also removes the former
app-owned LAN SSH rule. Pre-existing user firewall rules and SSH configuration
are never deleted or narrowed, so a user-owned rule may continue allowing LAN
access. A local check cannot verify a remote client's firewall path or tailnet
policy; test the generated tunnel from that client.

Tailscale SSH supports the generated local forwarding command, subject to the
tailnet policy. With OpenSSH, forwarding must also be permitted by the server's
existing SSH configuration. SSH access remains access to an OS account with that
account's permissions, rather than an inference-only credential.

References: [Tailscale SSH](https://tailscale.com/docs/features/tailscale-ssh),
[Tailscale installation](https://tailscale.com/docs/install),
[Tailscale operator permission](https://tailscale.com/docs/reference/troubleshooting/linux/linux-operator-permission),
[Tailscale firewall restrictions](https://tailscale.com/docs/how-to/secure-ubuntu-server-with-ufw),
and [OpenSSH forwarding](https://man.openbsd.org/ssh).

If the active Tailscale node changes, a known previously detected SSH IP, or an old IP still assigned to another local adapter, is reset to the new detected fallback. Other saved hostnames and explicit overrides are retained, but an address that does not identify the current node cannot unlock tunnel instructions. Use **Use detected address** to clear an obsolete override.
