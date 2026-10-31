# Secure network access

The simplest connection depends on where the client runs:

- On the same computer, use Llama Deck's loopback URL. No network setup is needed.
- On a trusted LAN, choose **LAN** for HTTP with an API key and no certificate setup.
- For browser chat outside the LAN, use **Chat remotely → Remote · Tailscale**. Inference harness public access remains a separate setup.
- An existing **SSH connection** can carry encrypted forwarding to a client-side loopback URL instead.

For a trusted LAN, Connect offers separate HTTP sharing on a private IPv4 interface (default port 8083). It requires a named API key, accepts private source addresses, and exposes inference routes only. HTTP does not encrypt prompts or credentials. Keep this port out of router forwarding. Public inference uses HTTPS; certificate trust instructions apply to that route. The private engine remains bound to loopback.

## Set up HTTPS

1. Open **Connect → Public internet** and turn on **Allow HTTPS connections**. The public address may be left empty to follow the detected WAN IPv4, or set to an explicit public IP/domain. The port defaults to `8443`.
2. Start the provider, and verify the HTTPS listener. Router forwarding and client reachability still need to be arranged separately.
3. Export the public CA when using the managed certificate. Never transfer a server or CA private key.
4. Create a named key under **API keys**, copy it once into the harness, and complete the harness instructions. Rotate a key to obtain a new secret, or delete it to revoke it. Existing installation keys migrate as **Existing harnesses** in HTTPS; old shared named keys also become HTTPS-only. Create new LAN keys for LAN harnesses.

**Connection settings**, in the Connect panel heading, contains the local API port and HTTPS listen interface on one row, with custom TLS certificate paths below. LAN and HTTPS address cards contain their own ports. Disabled LAN/HTTPS sharing hides its setup and harness instructions. The local API port changes only while the provider is stopped.

Changing the managed certificate's host/address set issues a new server certificate under the same CA, so clients keep the same trusted CA. A new interface discovered after the listener starts requires restarting the runner to capture its certificate coverage. Managed server certificates last a year and renew at gateway startup when fewer than 30 days remain; restart a continuously running listener periodically. The managed CA lasts ten years. Custom certificate renewal belongs to the user. Replacing custom files at the same paths requires a runner restart. Status reports the identity and bind address currently being served, not replacements pending on disk.

For a custom certificate issued by a private CA, include the public issuer
certificates in the configured PEM chain so the server can validate its own
listener. A private-CA leaf without its issuer can work for clients that already
trust that CA, but the server check cannot establish that chain. A self-signed
certificate is checked against the exact public identity loaded by the listener.
These server checks do not install trust on client computers.

## Client trust

A managed CA is not publicly trusted. The Connections page provides macOS Keychain and Windows current-user certificate-store steps, plus Linux/client-runtime guidance. For Node-based agents, set [`NODE_EXTRA_CA_CERTS`](https://nodejs.org/api/cli.html#node_extra_ca_certsfile) to the exported PEM file **before** starting the client. A running process does not adopt changes to this environment variable. A GUI background backend must inherit the setting too. Other TLS runtimes may use their own CA configuration.

A custom publicly trusted certificate generally requires no additional import. Both issuer trust and hostname matching must succeed. Never use an insecure flag or disable certificate verification to make a client connect.

## Outside the LAN

The dedicated private-VPN route has been removed from Connect. Chat remotely has a separate Tailscale setup for browser chat; see [CHAT_REMOTE.md](CHAT_REMOTE.md). It does not expose inference APIs through Tailscale automatically.

Direct internet HTTPS is an advanced alternative. It needs a reachable public address or DDNS hostname, TCP forwarding of the chosen HTTPS port to the runner, and a matching host-firewall rule. Do not forward the private engine port (`8082` by default), expose administrative endpoints, or use a DMZ. With upstream NAT or carrier-grade NAT, configuring your own router alone may not create inbound reachability; use a VPN instead. Router menus vary by firmware, so use the router vendor's current port-forwarding documentation.

## SSH alternative

Choose **SSH tunnel** in Connect. The first step checks and can enable the OS SSH server. Empty address and username fields then use the detected LAN IP and signed-in desktop username. Edit them if SSH uses a different account/address. Copy the complete command, for example:

```sh
ssh -N -L 127.0.0.1:18082:127.0.0.1:8082 -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -- 'alice@server.local'
```

This is a full client-terminal command, not a forwarding tuple. The example account/IP above are illustrative; the app uses the actual detected values. Expand **Ports and optional key file** for a non-default SSH port, a private-key path on the client or a different client tunnel port. The harness URL updates to use that same tunnel port. Key contents and passwords are never stored in these fields; only non-secret connection preferences are retained locally.

The command binds the client listener to loopback, fails if forwarding cannot be established, and enables liveness checks. Verify the server's host-key fingerprint before the first connection. Leave the terminal running and point the harness to the displayed client URL (`http://127.0.0.1:18082/v1` by default). Stop with Ctrl+C. The [OpenSSH manual](https://man.openbsd.org/ssh) documents forwarding and authentication options.

SSH must already be enabled and reachable, usually over a private VPN outside the LAN. Llama Deck does not create, update or silently launch a tunnel. The HTTPS listener is unnecessary for this route.

## Diagnose the right layer

The app's local check proves that the listener is running, its actual certificate chains to the expected CA and covers the advertised name, anonymous requests are refused, the current key works, the profile catalog is valid, and the private engine responds. It deliberately connects locally to avoid depending on router hairpin-NAT behavior. **External reachability remains not tested.**

Run the generated request from the real client's machine to check its network path and trust. The expected results are:

| Result                        | Check                                                                                                                                 |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| Timeout / cannot connect      | Runner state, exact address, VPN, host firewall and, for advanced public use, public routing.                                         |
| Certificate error             | Correct public CA imported in the actual client runtime, exact hostname covered by certificate, client restarted after trust changes. |
| HTTP 401                      | Current API key present in the correct client's credential store or environment. Rotation invalidates the old key.                    |
| Empty or missing model picker | API profiles enabled, full provider configuration registered, client catalog refreshed, conversation's profile selected.              |

OpenCode's `/connect` stores credentials; it does not itself register a custom provider's model catalog. The app exports a configuration using saved credentials as the primary route and an environment-variable alternative. See [client setup](CONNECTIONS.md).

## Exposed surface

Only `GET /v1/models` and POST requests to `/v1/chat/completions`, `/v1/completions`, `/v1/embeddings` and `/v1/rerank` are allowed. An allowed route does not guarantee every model implements it. Authentication is required for every shared route. Admin settings, control, logs, slots, downloads and filesystem access stay private. Browser-origin requests are rejected, uploads have a 16 MiB cap and 30-second deadline, and output streams without buffering the whole response.

Keys use 32 random bytes, are stored separately from settings and never included in status or exports. Rotation affects subsequent requests; it does not revoke an already accepted inference stream. A key grants inference resource use and access to exposed profile IDs. This is a single-owner runner, without per-user quotas or billing.
