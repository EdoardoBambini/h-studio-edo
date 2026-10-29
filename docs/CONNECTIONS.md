# Connections

Llama Deck has one private loopback inference endpoint and one optional authenticated HTTPS gateway. There is no plaintext LAN listener. Loading an older configuration disables its former LAN HTTP setting; existing HTTPS configuration and credentials remain intact.

| Client location                 | Connection                                 | Setup                                                                                                                                                                                         |
| ------------------------------- | ------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Same computer                   | `http://127.0.0.1:<api-port>/v1`           | Start the runner. A dummy key `local` satisfies clients that require one.                                                                                                                     |
| Another computer on the LAN     | `https://<runner-address>:<https-port>/v1` | Enable **Allow secure connections**, trust its certificate on the client, copy the API key.                                                                                                   |
| Outside the LAN                 | The same HTTPS endpoint over a private VPN | Install and configure the VPN on both computers, set the runner's VPN address in **Advanced connection options → DNS or public address**, and allow the HTTPS port through the host firewall. |
| Client with existing SSH access | `http://127.0.0.1:18082/v1` on the client  | Forward the runner's loopback API through SSH; the network segment is encrypted and authenticated by SSH.                                                                                     |

The Connect page owns all connection settings, keys, trust and client instructions; these controls are not duplicated in Settings. Its order is: connection, client setup, profile selection. A private VPN is the recommended off-LAN path because it avoids public port forwarding. [Tailscale's guided setup](https://tailscale.com/kb/1017/install), [WireGuard](https://www.wireguard.com/quickstart/), and [Headscale](https://headscale.net/stable/) are options; none is installed or configured by Llama Deck. A paid relay is not required by the app. HTTPS and the API key remain required over a VPN.

Direct public HTTPS remains an advanced option. The user must arrange a reachable hostname/address, router forwarding and firewall rules themselves. Llama Deck does not imply that a green local self-check proves internet reachability.

## Certificate trust

Managed TLS creates a private certificate authority for this installation. Its leaf certificate covers the advertised hostname and detected private/VPN IPv4 interface addresses. The default-route LAN IP is selected automatically and shown separately from the configured public/DNS hostname. Interface address changes renew the leaf at listener startup while preserving the CA. The displayed URL is usable only when the actual running certificate and bind interface cover it; another device still has to test reachability. Export only its public CA certificate to the client; never share the CA's private key or server private key. The API key is a separate secret.

The client must trust the issuer and use a name covered by the certificate. A custom certificate without the LAN IP cannot be used with an IP URL. Either supply the correct SANs, or make the client resolve its covered hostname to the runner's LAN IP and explicitly choose that hostname route. The page includes macOS Keychain, Windows current-user root store and Linux guidance. Node agents may use their own CA store: [`NODE_EXTRA_CA_CERTS`](https://nodejs.org/api/cli.html#node_extra_ca_certsfile) must be set before the process starts. GUI clients must inherit the relevant runtime setting too. A custom certificate from a publicly trusted issuer generally avoids this import step. Certificate verification is never disabled in client instructions.

The health action checks the listener, issuing CA, advertised name, rejection of anonymous requests, API key, catalog and private runner. It deliberately reports outside reachability as not tested. A request from the actual client is the reachability/trust test.

## Client setup and exports

Clients request **API profile IDs**, not GGUF filenames. All enabled profiles are exported together; profiles retain separate limits and capabilities. Model-default context resolves to each model's declared maximum. An unknown maximum remains unknown and numeric context/output limits are omitted. The generic output budget in exports is a client allocation policy, not an output maximum claimed from GGUF metadata.

[OpenCode stable 1.x](https://opencode.ai/docs/providers/#custom-provider) uses `provider.llama-deck`, `@ai-sdk/openai-compatible` and `options.baseURL`. The primary export uses a key saved through the provider form or `/connect` → Other → `llama-deck`; it does not force an environment variable. The advanced export uses `{env:LLAMA_DECK_API_KEY}` instead. The guide explains that connecting credentials alone does not register models and selecting a provider does not switch an existing conversation. Preview OpenCode schemas can differ from stable 1.x.

[Pi](https://github.com/badlogic/pi-mono/blob/main/packages/coding-agent/docs/models.md) uses `~/.pi/agent/models.json`. The export uses `$LLAMA_DECK_API_KEY` interpolation and `authHeader: true` for HTTPS, per its current official configuration resolver. Older Pi versions with a different credential-value resolver should follow their version's documentation. Opening `/model` reloads the catalog. Do not use Pi's separate router-start command: Llama Deck already owns inference.

Generic OpenAI-compatible clients get field-by-field instructions for the base URL, API key, model ID and Chat Completions protocol. Client-specific screens are not invented where unverified. The cURL example is a direct check from the client's machine; managed HTTPS needs the exported CA via `--cacert` unless it is already in that client's trust store.

## Security boundaries

The HTTPS gateway accepts authenticated inference only. Runner settings, model loading controls, file operations, downloads and administration remain loopback-only. Browser origins are rejected. API keys are compared using constant-time hashes, do not appear in status/configuration exports, and are not forwarded to the inference engine. Rotation invalidates old credentials immediately.

The SSH guide shows a complete `ssh -N -L ... username@detected-host` command. It prefills the desktop login and default LAN IP when available, allows editing SSH and client ports and an optional client key path, and keeps exported harness URLs synchronized with the tunnel port. SSH forwarding explicitly binds the client listener to `127.0.0.1`, fails if its port is occupied, and has liveness checks. SSH must already be configured; verify the runner's SSH host key before accepting a first connection. The app does not create or update tunnels automatically.
