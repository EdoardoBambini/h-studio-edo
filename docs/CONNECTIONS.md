# Connections

Llama Deck has a private loopback API, optional LAN HTTP sharing, and an optional HTTPS gateway for public connections. Both network listeners accept named API keys managed in Connect. LAN HTTP is off by default and binds to a private IPv4 interface; it accepts private peers and inference routes only.

| Client location                 | Connection                                 | Setup                                                                                                                                                                                         |
| ------------------------------- | ------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Same computer                   | `http://127.0.0.1:<api-port>/v1`           | Start the runner. A dummy key `local` satisfies clients that require one.                                                                                                                     |
| Another computer on the LAN     | `http://<runner-lan-ip>:8083/v1` | Select **LAN**, enable **Allow LAN connections**, and copy the URL and API key. No certificate setup is required.                                                                                                   |
| Client with existing SSH access | `http://127.0.0.1:18082/v1` on the client  | Forward the runner's loopback API through SSH; the network segment is encrypted and authenticated by SSH.                                                                                     |

The Connect page owns all connection settings, keys, trust and client instructions; these controls are not duplicated in Settings. One panel combines the selected route, its setup and client instructions. The endpoint appears only in the selected client’s manual fields, configuration or command. Client setup can be prepared while the provider is stopped; sharing status is shown neutrally. The catalog stays beside it. Connection settings opens from the panel heading and contains the local API port, HTTPS bind interface and custom TLS paths. Route address cards own the LAN/HTTPS ports. Disabled sharing hides its address, keys and harness instructions. SSH setup checks the local SSH banner and offers a native administrative setup action before the address/login step. Empty SSH fields use the detected LAN address and desktop username.

API keys are named, shown once on creation or rotation, and stored as SHA-256 hashes. A shared list applies to LAN and HTTPS; deleting or rotating a key affects new requests immediately without restarting the provider. The old installation key migrates to **Existing harnesses**, preserving client access while removing its plaintext file. Self-checks use a separate private credential that is not exposed through app or service commands.

Direct public HTTPS accepts either a reachable public IP or a DNS name. A domain is optional. The address field is in the main route flow, and private LAN addresses are identified instead of being presented as internet addresses. The user must arrange router forwarding and firewall rules themselves. Llama Deck does not imply that a green local self-check proves internet reachability.

## Shared HTTPS setup for VPN and internet

Managed TLS creates a private certificate authority for this installation. Its leaf certificate covers the advertised hostname and detected private/VPN IPv4 interface addresses. The default-route LAN IP is selected automatically and shown separately from the configured public/DNS hostname. Interface address changes renew the leaf at listener startup while preserving the CA. The displayed URL is usable only when the actual running certificate and bind interface cover it; another device still has to test reachability. Export only its public CA certificate to the client; never share the CA's private key or server private key. The API key is a separate secret.

The client must trust the issuer and use a name covered by the certificate. A custom certificate must cover the selected VPN or public address. The page includes macOS Keychain, Windows current-user root store and Linux guidance. Node agents may use their own CA store: [`NODE_EXTRA_CA_CERTS`](https://nodejs.org/api/cli.html#node_extra_ca_certsfile) must be set before the process starts. GUI clients must inherit the relevant runtime setting too. A custom certificate from a publicly trusted issuer generally avoids this import step. Certificate verification is never disabled in client instructions.

The health action checks the listener, issuing CA, advertised name, rejection of anonymous requests, API key, catalog and private runner. It deliberately reports outside reachability as not tested. A request from the actual client is the reachability/trust test.

## Client setup and exports

Clients request **API profile IDs**, not GGUF filenames. All enabled profiles are exported together; profiles retain separate limits and capabilities. Profiles inherit the app context by default (32K initially); selecting Model limit resolves to the model's declared maximum. An unknown maximum remains unknown and numeric context/output limits are omitted. The generic output budget in exports is a client allocation policy, not an output maximum claimed from GGUF metadata.

[OpenCode stable 1.x](https://opencode.ai/docs/providers/#custom-provider) uses `provider.llama-deck`, `@ai-sdk/openai-compatible` and `options.baseURL`. The primary export uses a key saved through the provider form or `/connect` → Other → `llama-deck`; it does not force an environment variable. The advanced export uses `{env:LLAMA_DECK_API_KEY}` instead. The guide explains that connecting credentials alone does not register models and selecting a provider does not switch an existing conversation. Preview OpenCode schemas can differ from stable 1.x.

[Pi](https://github.com/badlogic/pi-mono/blob/main/packages/coding-agent/docs/models.md) uses `~/.pi/agent/models.json`. The export uses `$LLAMA_DECK_API_KEY` interpolation and `authHeader: true` for LAN HTTP and HTTPS, per its current official configuration resolver. Older Pi versions with a different credential-value resolver should follow their version's documentation. Opening `/model` reloads the catalog. Do not use Pi's separate router-start command: Llama Deck already owns inference.

Generic OpenAI-compatible clients get field-by-field instructions for the base URL, API key, model ID and Chat Completions protocol. Client-specific screens are not invented where unverified. The cURL example is a direct check from the client's machine; managed HTTPS needs the exported CA via `--cacert` unless it is already in that client's trust store.

## Security boundaries

Both network gateways accept authenticated inference only. Runner settings, model loading controls, file operations, downloads and administration remain loopback-only. Browser origins are rejected. API keys are compared using constant-time hashes, do not appear in status/configuration exports, and are not forwarded to the inference engine. Rotation invalidates old credentials immediately.

The SSH guide shows a complete `ssh -N -L ... username@detected-host` command. It prefills the desktop login and default LAN IP when available, allows editing SSH and client ports and an optional client key path, and keeps exported harness URLs synchronized with the tunnel port. SSH forwarding explicitly binds the client listener to `127.0.0.1`, fails if its port is occupied, and has liveness checks. SSH must already be configured; verify the runner's SSH host key before accepting a first connection. The app does not create or update tunnels automatically.

## Public IP, domain, and certificates

A public router IP is sufficient with Llama Deck's managed private CA. The client imports that CA and connects using exactly the configured IP. A domain is more convenient when the ISP changes the IP: dynamic DNS can keep the name pointing to the router, while clients retain the same URL. Neither choice bypasses CGNAT, router forwarding, or a host firewall. Test from another network; a host self-check deliberately does not claim public reachability.

For clients that should not import a private CA, supply a publicly trusted PEM certificate and key under Connection settings. The app does not run an ACME client or renew those certificates. Publicly trusted IP certificates are now possible: [Let's Encrypt's January 2026 announcement](https://letsencrypt.org/2026/01/15/6day-and-ip-general-availability/) specifies IPv4/IPv6 and 160-hour certificates, so reliable automated renewal is essential. [Certbot IP support](https://letsencrypt.org/2026/03/11/shorter-certs-certbot/) also requires deployment hooks to reload the serving process. A domain is therefore convenient, rather than an absolute TLS requirement.

The dedicated VPN route is removed from Connect. Public harness connection redesign is deferred. Tailscale setup in Chat remotely applies to the browser chat, independently of these inference gateways.

References checked against provider documentation: [LM Studio LAN serving](https://lmstudio.ai/docs/developer/core/server/serve-on-network) and [server settings](https://lmstudio.ai/docs/developer/core/server/settings) provide LAN binding and API-token controls. [Ollama's FAQ](https://docs.ollama.com/faq) documents network binding, reverse proxies, and third-party tunnels; [its authentication documentation](https://docs.ollama.com/api/authentication) distinguishes its unauthenticated local API from authenticated hosted services. These are separate from making a home router reachable.

## Chat remotely

Chat remotely shares the desktop chat application and agent, independently of inference API sharing. Its switch is in Settings and its pairing/device modal opens from the chat composer, including while sharing is disabled. Connect remains exclusively for external clients using the inference APIs. See the remote-chat documentation for pairing and lifecycle details.

Input validation is shown in a small anchored popover at the affected field and clears when that field changes. It does not create a persistent warning panel. Operational failures use notifications; certificate self-check results remain in their dedicated health view.

Empty LAN address fields follow the detected local interface; overrides must be assigned to this computer. An empty public address follows the public IPv4 address detected over HTTPS using api.ipify.org (cached for five minutes). Detection runs only when the public route is selected or an enabled HTTPS listener starts. The certificate includes the resolved address; its configuration stays automatic rather than saving the detected IP as a permanent override. A changed WAN IP requires clients to use the new address and the app to refresh its listener; no DDNS service is installed.

The How to connect panel uses a shared numbered setup guide. LAN has address/port and API-key steps followed by unnumbered client settings. Public internet adds certificate trust as step 2 and client settings as step 4. SSH client settings are step 4 of its existing guide. Local client settings are unnumbered. Address and port edits autosave after a short typing pause or when leaving a field; invalid/incomplete values are not persisted. Changes typed during an earlier save remain in the field and are saved afterwards.
