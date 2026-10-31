# Network access

Connect offers three routes:

- **This computer — Local endpoint:** a harness on the host uses its loopback API.
- **Same network — HTTP over LAN:** a harness on a trusted LAN uses the host's private IP and a named API key.
- **Remote client — Encrypted SSH + Tailscale:** Tailscale connects the devices; an SSH tunnel carries the host's loopback API to the client.

Browser chat is separate. **Chat remotely** shares the host's chat interface without configuring a harness or an SSH tunnel. Its Tailscale setup uses the same system installation and signed-in connection as Connect. See [CHAT_REMOTE.md](CHAT_REMOTE.md).

## Same network

1. Open **Connect → Same network** and enable **Allow LAN connections**.
2. Keep the detected address or enter another private IPv4 address assigned to this host. The default port is `8083`; valid address and port edits save automatically.
3. Create a named API key and copy it into the harness. The secret is shown only on creation or rotation. Deleting or rotating a key affects subsequent requests.
4. Follow **Use these settings on the client** for the selected harness, then send a request from that device.

HTTP does not encrypt prompts or keys. Use a trusted private network and do not forward the LAN port through a router. The gateway accepts private source addresses and inference routes only. Keys from the former HTTPS listener do not grant LAN access.

## Remote client

1. Open **Connect → Remote client** and enable **Allow remote connections**. Choose the Tailscale setup action to install and connect it on the host, or sign in if already installed. Opening Connect only checks status; it does not install or start login without user action.
2. Install Tailscale on the client and connect it to the same Tailscale account/network. Check access rules if using a restricted tailnet.
3. Enable OpenSSH Server on the host when requested. The app checks its status and offers a native setup action if it is unavailable. System administration is requested only when setup needs it.
4. Use the detected Tailscale address and desktop username, or supply a different SSH login. Copy the complete command into a terminal on the client. For example:

```sh
ssh -N -L 127.0.0.1:18082:127.0.0.1:8085 -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -- 'alice@100.80.0.17'
```

5. Verify the host's SSH fingerprint before accepting the first connection. Authenticate with the host's SSH account, leave the terminal open, and point the harness to `http://127.0.0.1:18082/v1`. No API key is required; use `local` if the harness requires a value. Stop the tunnel with Ctrl+C.

The example account and IP are illustrative; the app uses the actual detected values. **Ports and optional key file** changes the client tunnel port, SSH server port or private-key path on the client. Harness instructions always use the same tunnel port. Only non-secret preferences are retained; passwords and private-key contents are not stored.

The command binds its client listener to loopback, refuses to continue if forwarding cannot be established, and includes liveness checks. Its `127.0.0.1` URL is on the client, even when the provider is elsewhere. Encryption covers the network connection through Tailscale and SSH.

Linux first-time Tailscale setup grants the desktop user Tailscale's operator role during package installation, allowing login to continue without another administrative request. macOS may also require VPN or system-extension approval from the OS. Existing installations and connections are reused by both Connect and Chat remotely.

For access immediately after host startup, enable **Provider before login**. Linux and Windows setup checks persistent SSH/Tailscale startup, including Windows unattended mode. On macOS, confirm the app's system Tailscale setup and finish browser sign-in; the bundled component needs no Homebrew, Go or terminal installation. It retains the old GUI profile and restores the prior runtime/state/GUI connection after failed setup or authentication. An initial switch can create a new tailnet node and IP: use the refreshed SSH command and re-pair browser chat at that address if needed. Future boots reuse the saved node.

No public IP, private domain, router forwarding or client certificate import is required. Llama Deck does not enable Tailscale SSH, alter tailnet access policies, advertise subnet routes, choose an exit node or silently launch a tunnel. The host must stay online; the firewall and tailnet rules must allow the SSH connection. See the [OpenSSH manual](https://man.openbsd.org/ssh) and [Tailscale installation documentation](https://tailscale.com/docs/install).

The host must have its storage and network available before desktop login. An encrypted disk still needs its OS boot unlock. A client SSH tunnel may exit when the host restarts; reconnect it with the generated command or a client-side reconnect mechanism. Browser chat connects through Tailscale without an SSH tunnel.

## Former public HTTPS setup

Public HTTPS is no longer offered in Connect and the old gateway is disabled, including for existing enabled configurations. Certificate and key data are retained without enabling a listener. Remove any router forwarding or firewall exposure configured for the old public HTTPS port; the app does not edit router settings.

**Advanced settings** contains the local API port and the LAN listen interface. The local API port is used by same-computer harnesses; stop the provider before changing it. LAN keeps its own port in its address step. The remote tunnel endpoint has a separate loopback-only port, initially `8085`, in Advanced settings.

## Diagnose the connection

Test with the generated request from the actual harness machine:

| Result | Check |
| --- | --- |
| LAN timeout | Provider running, correct local address/port, LAN sharing enabled, host firewall. |
| SSH timeout | Tailscale connected on both devices, host Tailscale address, tailnet rules, OpenSSH status and firewall. |
| SSH authentication failed | Host SSH username, account password or allowed client key. Tailscale login does not replace SSH account authentication. |
| Tunnel port already in use | Close the previous tunnel or choose another client tunnel port in Connect. |
| HTTP 401 on LAN | Current LAN API key in the correct harness credential store or environment. Rotation invalidates the old key. |
| Missing models | Enabled API profiles, full provider configuration registered, harness catalog refreshed, profile selected in the conversation. |

OpenCode's `/connect` stores credentials; it does not itself register a custom provider's model catalog. The app exports a configuration using saved LAN credentials as the primary route and an environment-variable alternative. See [client setup](CONNECTIONS.md).

## Shared API surface

The LAN gateway allows `GET /v1/models` and POST requests to `/v1/chat/completions`, `/v1/completions`, `/v1/embeddings` and `/v1/rerank`. A route does not guarantee that every model implements it. API-key authentication is required on LAN; SSH authenticates tunneled access. Admin settings, control, logs, slots, downloads and filesystem operations are excluded. Browser-origin requests are rejected; uploads have a 16 MiB cap and 30-second deadline. Output streams without buffering the whole response.

LAN keys contain 32 random bytes and are stored as hashes outside settings. Rotation affects subsequent requests, not already accepted streams. A key grants inference resource use and access to exposed profile IDs. There are no per-user quotas or billing.

The generated SSH command forwards the dedicated loopback-only remote endpoint. SSH authenticates access; no additional API key is required. Allow remote connections stops or starts this endpoint without changing the OS SSH or Tailscale services. Regenerate old commands targeting the raw API port and follow the updated client instructions. SSH accounts remain trusted OS accounts with their normal local permissions.
