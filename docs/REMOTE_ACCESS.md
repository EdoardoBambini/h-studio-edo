# Secure network access

The simplest connection depends on where the client runs:

- On the same computer, use Llama Deck's loopback URL. No network setup is needed.
- On another computer, use **HTTPS with an API key**, including on the same LAN.
- Outside the LAN, use that HTTPS endpoint through a **private VPN**. This avoids publishing the runner or opening a router port.
- An existing **SSH connection** can carry encrypted forwarding to a client-side loopback URL instead.

There is no plaintext LAN inference option. Old configurations are migrated with HTTP sharing disabled; HTTPS settings, API keys and certificates are retained. The private engine is never rebound to a network interface.

## Set up HTTPS

1. Open **Connect → Another computer → Same LAN**. The app chooses the runner's detected address using the operating system's default route. It shows the actual LAN IP separately from configured DNS/public addresses. Other interface candidates are available under a disclosure if needed.
2. Turn on **Allow secure connections**. This saves immediately, choosing the detected LAN address if no advertised name exists. Start the runner. The default HTTPS listener uses port `8443` on IPv4 interfaces.
3. Managed certificates cover the configured hostname, detected private IPv4 addresses and supported VPN interface addresses (`100.64.0.0/10`). The page offers a LAN URL only when the actual running certificate covers the selected IP and the listener binds its interface. A custom certificate is never assumed to cover an IP.
4. Export the **public CA certificate** and use **Copy API key** directly in Connect. Transfer them privately to the intended client. The public CA establishes trust; the API key is a secret. Never transfer server or CA private keys.
5. On the client, complete the certificate instructions shown in Connect, then copy the client-specific fields or generated configuration. Select an exposed API profile and send a short message.

**Advanced connection options** in Connect contain DNS/public hostname, HTTPS bind address and port, custom PEM paths, and the local API port. Ordinary LAN setup does not require editing them. The local API port can change only while the runner is stopped. Settings does not duplicate these controls. Cancelling the advanced dialog with edits offers save, discard or return to editing.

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

The recommended route is a private VPN on both computers. [Tailscale's install guide](https://tailscale.com/kb/1017/install) provides a guided option. [WireGuard](https://www.wireguard.com/quickstart/) and [Headscale](https://headscale.net/stable/) support user-managed infrastructure. The app does not require or install a paid relay, configure a VPN, or alter the router. Review the chosen VPN's account and access policies separately.

Choose **Away · private VPN** and enter the runner's VPN name/address; detected supported VPN addresses are prefilled when available. For a VPN DNS name, add it under **Advanced connection options → DNS or public address** so the certificate covers it. Permit the HTTPS port in the host firewall. Keep HTTPS and API-key authentication enabled over the VPN. Encryption in a VPN does not make a remote HTTP URL an accepted Llama Deck endpoint.

Direct internet HTTPS is an advanced alternative. It needs a reachable public address or DDNS hostname, TCP forwarding of the chosen HTTPS port to the runner, and a matching host-firewall rule. Do not forward the private engine port (`8082` by default), expose administrative endpoints, or use a DMZ. With upstream NAT or carrier-grade NAT, configuring your own router alone may not create inbound reachability; use a VPN instead. Router menus vary by firmware, so use the router vendor's current port-forwarding documentation.

## SSH alternative

Choose **SSH tunnel** in Connect. The runner's detected LAN IP and signed-in desktop username are filled in when available. Edit them if SSH uses a different account/address. Copy the complete command, for example:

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
