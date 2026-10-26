# HTTPS inference access

Llama Deck's private llama.cpp API stays on loopback. An optional, separate HTTPS
listener exposes inference routes with a standard `Authorization: Bearer` API key.
The gateway uses open-source Rustls/Axum, needs no hosted relay or subscription,
and runs in the same Llama Deck process that owns the inference engine.

## Configure the app

1. Start the runner and open **Settings → Remote access**.
2. Enter the public hostname or IP clients will use. Do not include `https://`,
   a port or a path. Use a fixed hostname with DDNS when the public IP changes.
3. Keep the default HTTPS port `8443` and listener `0.0.0.0` for IPv4 access.
4. Leave certificate paths empty to generate a local certificate authority and
   server certificate. Alternatively supply a certificate chain and matching
   unencrypted private-key file that the runner user can read.
5. Save and enable HTTPS. Verify that its status is running before forwarding ports.
6. In **Connections**, reveal/copy the key and export the CA certificate to each
   trusted client. The CA certificate is public; its private key stays on the server.

The advertised hostname/IP must match the certificate. Changing that field issues
a new server certificate under the same local CA, so clients do not need a new CA.
Automatic server certificates last one year and are renewed at gateway startup
when fewer than 30 days remain. Restart the runner periodically; a continuously
running listener does not replace its identity mid-connection. The local CA lasts
10 years. Custom certificates remain the administrator's renewal responsibility. After replacing a certificate or key at the same paths, restart the runner to reload the identity; the displayed fingerprint describes the identity actually served while HTTPS is running.

API keys are generated from 32 random bytes, stored separately from app settings,
and revealed only by an explicit command. Rotation immediately invalidates the old
key for subsequent requests; an inference stream already accepted is not revoked.
Configuration exports reference `LLAMA_DECK_API_KEY`, rather than embedding a secret.

## Router setup for remote HTTPS

If you need direct internet access, reserve the host's LAN address in your
router's DHCP settings. Forward only the TCP port selected for the HTTPS
listener (default `8443`) to that host. Keep the private engine and any
unencrypted LAN listener off the public internet. Avoid a DMZ.

If Ubuntu's firewall is enabled, allow the selected listener port there too:

```sh
sudo ufw status
sudo ufw allow 8443/tcp comment 'Llama Deck HTTPS'
```

A dynamic public IP can change after a router reconnect. Either update the app's
advertised IP and clients or configure a dynamic DNS hostname on the router.
You still need inbound connectivity and a forwarding rule.

## Verify from outside the LAN

Use a client on another network to avoid relying on NAT loopback.
Save the exported CA as
`~/.config/llama-deck/ca.pem` and set the real key in your shell without putting it
in command history:

```sh
read -r -s LLAMA_DECK_API_KEY
export LLAMA_DECK_API_KEY
curl --cacert "$HOME/.config/llama-deck/ca.pem" \
  -H "Authorization: Bearer $LLAMA_DECK_API_KEY" \
  https://YOUR_HOST:8443/v1/models
```

Without a valid key the response must be `401`. With the key, the catalog should
contain the enabled API aliases. An administrative path such as `/models/load`
returns `404` even with the key. Make one real inference request before considering
remote operation verified. Do not bypass certificate verification.

If no connection reaches the listener, compare the router's WAN IPv4 with the
public IPv4 seen outside. A WAN address in `10.0.0.0/8`, `172.16.0.0/12`,
`192.168.0.0/16` or `100.64.0.0/10` indicates upstream/private addressing; local
port forwarding alone cannot traverse that. Ask the ISP about a reachable public
IPv4 or use a separately configured VPN/SSH route. Llama Deck does not claim that
saving a forwarding rule proves external reachability.

## External harnesses

Copy the **HTTPS** configuration from Connections: it contains all enabled profiles,
uses `https://YOUR_HOST:8443/v1`, and references the API-key environment variable.
For a local CA, configure the client's trust store before starting it. For Node/Bun
clients such as Pi and supported OpenCode CLI versions:

```sh
export NODE_EXTRA_CA_CERTS="$HOME/.config/llama-deck/ca.pem"
opencode
```

A managed OpenCode background service needs the variable in its own environment
and a restart; see [OpenCode network settings](https://opencode.ai/v2/docs/network/).
Other clients may use the OS certificate store or a provider-specific CA setting.
A custom certificate signed by a public CA avoids private-CA setup on clients.

The existing SSH mode remains available and needs no HTTPS listener. Keep both
SSH and local provider URLs on loopback; use the generated connection examples.

## Exposed surface

Only `GET /v1/models` and POST requests to `/v1/chat/completions`, `/v1/completions`,
`/v1/embeddings` and `/v1/rerank` pass through. A route being allowed does not mean
every model implements it. Admin endpoints, settings, logs, slots, downloads and
filesystem access are not exposed. Request bodies are capped at 16 MiB and have
a 30-second upload deadline; output remains streamed, including SSE.

The key grants use of inference resources and access to advertised model aliases.
This is a single-owner runner, without multi-user quotas or request billing.
Close the forwarding rule or disable remote access when it is no longer needed.
