# Secure network access

The simplest connection depends on where the client runs:

- On the same computer, use Llama Deck's loopback URL. No network setup is needed.
- On another computer, use **HTTPS with an API key**, including on the same LAN.
- Outside the LAN, use that HTTPS endpoint through a **private VPN**. This avoids publishing the runner or opening a router port.
- An existing **SSH connection** can carry encrypted forwarding to a client-side loopback URL instead.

There is no plaintext LAN inference option. Old configurations are migrated with HTTP sharing disabled; HTTPS settings, API keys and certificates are retained. The private engine is never rebound to a network interface.

## Set up HTTPS

1. Open **Settings → Secure access from another computer** on the runner computer and turn on **Allow secure connections**.
2. In **Address clients will use**, enter the exact hostname or IP the client will use, without a scheme, port or path. For LAN use, reserve the computer's DHCP address or use a working stable hostname. For VPN use, enter its VPN hostname/address.
3. Keep the default HTTPS port `8443` unless it is occupied. The bind address is an advanced setting; `0.0.0.0` listens on IPv4 interfaces. To limit exposure to a VPN, select that interface's address instead.
4. Leave certificate paths empty for a managed certificate authority and server certificate. A custom PEM certificate chain and matching private key are an advanced alternative. Use a certificate covering the client hostname.
5. Save, then start the runner. The HTTPS listener starts with the runner. Use **Check connection** to verify its local operation.
6. In **Settings → API credentials and TLS trust**, copy the API key and export the **public CA certificate**. Transfer them privately to the intended client. The public CA is for trust; the API key is a secret. Never transfer server or CA private keys.
7. On the client, complete the certificate instructions shown in **Connections**, then copy its client-specific fields or generated configuration. Select an exposed API profile and send a short message.

Changing the advertised hostname issues a new server certificate under the same managed CA, so clients can keep the same trusted CA. Managed server certificates last a year and renew at gateway startup when fewer than 30 days remain; restart a continuously running listener periodically. The managed CA lasts ten years. Custom certificate renewal belongs to the user. Replacing custom files at the same paths requires a runner restart. Status shows the identity currently being served.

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

Use the runner's VPN name/address as the HTTPS client hostname and permit its selected HTTPS port in the host firewall. Keep HTTPS and API-key authentication enabled over the VPN. Encryption in a VPN does not make a remote HTTP URL an accepted Llama Deck endpoint.

Direct internet HTTPS is an advanced alternative. It needs a reachable public address or DDNS hostname, TCP forwarding of the chosen HTTPS port to the runner, and a matching host-firewall rule. Do not forward the private engine port (`8082` by default), expose administrative endpoints, or use a DMZ. With upstream NAT or carrier-grade NAT, configuring your own router alone may not create inbound reachability; use a VPN instead. Router menus vary by firmware, so use the router vendor's current port-forwarding documentation.

## SSH alternative

Choose **SSH tunnel** in Connections, enter the destination normally used by SSH, and run the generated command on the client. The command explicitly binds `127.0.0.1:18082`, fails if forwarding cannot be established, and enables liveness checks. Verify the server's host-key fingerprint before a first connection. Leave the terminal running and point the harness to `http://127.0.0.1:18082/v1`; the network segment is encrypted and authenticated by SSH. Stop with Ctrl+C.

SSH must already be enabled and reachable, usually over a private VPN outside the LAN. Llama Deck does not create, update or silently launch a tunnel. The HTTPS listener is unnecessary for this route.

## Diagnose the right layer

The app's local check proves that the listener is running, its actual certificate chains to the expected CA and covers the advertised name, anonymous requests are refused, the current key works, the profile catalog is valid, and the private engine responds. It deliberately connects locally to avoid depending on router hairpin-NAT behavior. **External reachability remains not tested.**

Run the generated request from the real client's machine to check its network path and trust. The expected results are:

| Result | Check |
| --- | --- |
| Timeout / cannot connect | Runner state, exact address, VPN, host firewall and, for advanced public use, public routing. |
| Certificate error | Correct public CA imported in the actual client runtime, exact hostname covered by certificate, client restarted after trust changes. |
| HTTP 401 | Current API key present in the correct client's credential store or environment. Rotation invalidates the old key. |
| Empty or missing model picker | API profiles enabled, full provider configuration registered, client catalog refreshed, conversation's profile selected. |

OpenCode's `/connect` stores credentials; it does not itself register a custom provider's model catalog. The app exports a configuration using saved credentials as the primary route and an environment-variable alternative. See [client setup](CONNECTIONS.md).

## Exposed surface

Only `GET /v1/models` and POST requests to `/v1/chat/completions`, `/v1/completions`, `/v1/embeddings` and `/v1/rerank` are allowed. An allowed route does not guarantee every model implements it. Authentication is required for every shared route. Admin settings, control, logs, slots, downloads and filesystem access stay private. Browser-origin requests are rejected, uploads have a 16 MiB cap and 30-second deadline, and output streams without buffering the whole response.

Keys use 32 random bytes, are stored separately from settings and never included in status or exports. Rotation affects subsequent requests; it does not revoke an already accepted inference stream. A key grants inference resource use and access to exposed profile IDs. This is a single-owner runner, without per-user quotas or billing.
