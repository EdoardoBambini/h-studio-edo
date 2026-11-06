export type McpTransport = "stdio" | "http";
export type McpIntegrationStatus = "disabled" | "notConnected" | "connecting" | "ready" | "error" | "needsAuth";
export interface McpTool {
  name: string;
  description: string;
  inputSchema?: unknown;
  readOnly?: boolean;
}
export interface McpIntegration {
  id: string;
  catalogId?: string | null;
  icon?: string | null;
  name: string;
  description: string;
  transport: McpTransport;
  command: string;
  args: string[];
  cwd?: string | null;
  url: string;
  enabled: boolean;
  hasSecret: boolean;
  envNames: string[];
  headerNames?: string[];
  status: McpIntegrationStatus;
  error?: string | null;
  tools: McpTool[];
  serverName?: string | null;
}
export interface McpIntegrationInput {
  id?: string | null;
  catalogId?: string | null;
  icon?: string | null;
  name: string;
  description: string;
  transport: McpTransport;
  command: string;
  args: string[];
  cwd?: string | null;
  url: string;
  enabled: boolean;
  secret?: string | null;
  env?: Record<string, string>;
  headers?: Record<string, string>;
}
export interface McpIntegrationCredentialsInput {
  id: string;
  secret?: string;
  env?: Record<string, string>;
  headers?: Record<string, string>;
}
export interface IntegrationCredentialRow extends IntegrationSecretRow {clear?: boolean}
export interface IntegrationCredentialsDraft {
  id: string; name: string; transport: McpTransport; command: string; args: string[]; url: string;
  enabled: boolean; hasSecret: boolean; secret: string; removeSecret: boolean;
  env: IntegrationCredentialRow[]; headers: IntegrationCredentialRow[];
}
export function integrationCredentialsDraft(item: McpIntegration): IntegrationCredentialsDraft {
  return {id:item.id, name:item.name, transport:item.transport, command:item.command, args:item.args, url:item.url,
    enabled:item.enabled, hasSecret:item.hasSecret, secret:"", removeSecret:false,
    env:item.envNames.map(name => ({name,value:""})), headers:(item.headerNames || []).map(name => ({name,value:""}))};
}
/** Only edited credentials leave the form; identity/recipe fields never enter this API. */
export function integrationCredentialsInput(draft: IntegrationCredentialsDraft): McpIntegrationCredentialsInput {
  const result: McpIntegrationCredentialsInput = {id:draft.id};
  const changes = (rows: IntegrationCredentialRow[], kind: "env" | "headers") => integrationSecretValues(
    rows.filter(row => row.clear || row.value !== "").map(row => ({name:row.name,value:row.clear ? "" : row.value})), kind);
  if (draft.transport === "http") {
    if (draft.secret || draft.removeSecret) result.secret = draft.removeSecret && !draft.secret ? "" : draft.secret;
    const headers = changes(draft.headers,"headers");if (Object.keys(headers).length) result.headers = headers;
  } else {
    const env = changes(draft.env,"env");if (Object.keys(env).length) result.env = env;
  }
  return result;
}
export interface IntegrationCatalogEntry {
  marketplace?: {sourceId: string; entryId: string; revision: string};
  id: string;
  name: string;
  description: string;
  website?: string;
  icon?: string | null;
  transport?: McpTransport;
  command?: string;
  args?: string[];
  cwd?: string | null;
  url?: string;
  requiresAuth?: boolean;
  manualSetup?: boolean;
  supported?: boolean;
  requiresConfiguration?: boolean;
  requiredEnvironment?: string[];
  requiredHeaders?: string[];
  source?: string;
  version?: string;
  setupNotes?: string;
}
export interface IntegrationCatalogPage { entries: IntegrationCatalogEntry[]; cursor?: string | null }
/** Marketplace discoveries open package review, never a blank MCP editor. */
export function pluginMarketplaceTarget(entry: IntegrationCatalogEntry) {
  if (!entry.marketplace) return null;
  const {sourceId, entryId, revision} = entry.marketplace;
  if (typeof sourceId !== "string" || !sourceId || sourceId.length > 120 ||
      typeof entryId !== "string" || !entryId || entryId.length > 512 ||
      typeof revision !== "string" || !/^[a-f0-9]{64}$/.test(revision))
    throw new Error("This plugin result is no longer available. Search its marketplace again.");
  return {sourceId, id: entryId, revision};
}
export function canSearchIntegrationRegistry(query: string) {
  return [...query.trim()].length >= 3;
}
export interface IntegrationSecretRow { name: string; value: string }
export interface IntegrationDraft {
  id?: string;
  catalogId?: string;
  icon: string;
  name: string;
  description: string;
  transport: McpTransport;
  command: string;
  args: string;
  cwd: string;
  url: string;
  enabled: boolean;
  secret: string;
  removeSecret: boolean;
  hasSecret: boolean;
  replaceEnv: boolean;
  replaceHeaders: boolean;
  envNames: string[];
  headerNames: string[];
  env: IntegrationSecretRow[];
  headers: IntegrationSecretRow[];
  trustedCommand: boolean;
  setupNotes: string;
}
export function integrationDraft(source?: McpIntegration | IntegrationCatalogEntry): IntegrationDraft {
  const installed = source && "enabled" in source ? source : undefined;
  return {
    id: installed?.id,
    catalogId: installed ? installed.catalogId || undefined : source?.id,
    icon: source?.icon || "",
    name: source?.name || "",
    description: source?.description || "",
    transport: source?.transport || "stdio",
    command: source?.command || "",
    args: source?.args?.join("\n") || "",
    cwd: source?.cwd || "",
    url: source?.url || "",
    enabled: installed?.enabled ?? true,
    secret: "",
    removeSecret: false,
    hasSecret: installed?.hasSecret ?? false,
    replaceEnv: !installed,
    replaceHeaders: !installed,
    envNames: installed?.envNames || [],
    headerNames: installed?.headerNames || [],
    env: source && "requiredEnvironment" in source ? (source.requiredEnvironment || []).map(name => ({name, value: ""})) : [],
    headers: source && "requiredHeaders" in source ? (source.requiredHeaders || []).map(name => ({name, value: ""})) : [], trustedCommand: false,
    setupNotes: source && "setupNotes" in source ? source.setupNotes || "" : "",
  };
}
export class IntegrationFieldError extends Error {
  constructor(readonly field: string, message: string) { super(message); }
}
export function integrationSecretValues(rows: IntegrationSecretRow[], kind: "env" | "headers") {
  const values: Record<string, string> = Object.create(null);
  const seen = new Set<string>();
  for (const row of rows) {
    const name = row.name.trim();
    if (!name && !row.value) continue;
    const valid = kind === "env" ? /^[A-Za-z_][A-Za-z0-9_]*$/.test(name) : /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(name);
    if (!valid) throw new IntegrationFieldError(`integration-${kind}`, kind === "env" ? "Enter a valid environment variable name." : "Enter a valid HTTP header name.");
    const key = kind === "headers" ? name.toLowerCase() : name;
    if (seen.has(key)) throw new IntegrationFieldError(`integration-${kind}`, `Remove the duplicate ${kind === "env" ? "variable" : "header"} ${name}.`);
    if (kind === "headers" && ["host", "content-length", "connection", "transfer-encoding", "accept", "content-type", "mcp-session-id", "mcp-protocol-version"].includes(key))
      throw new IntegrationFieldError("integration-headers", "This header is managed by the MCP connection.");
    if (kind === "headers" && /[\r\n]/.test(row.value)) throw new IntegrationFieldError("integration-headers", "Header values cannot contain line breaks.");
    seen.add(key); values[name] = row.value;
  }
  return values;
}
export function isMcpLoopbackHost(hostname: string) {
  const host = hostname.toLowerCase();
  return host === "localhost" || host === "[::1]" || /^127(?:\.\d{1,3}){3}$/.test(host);
}
export function integrationInput(draft: IntegrationDraft): McpIntegrationInput {
  if (!draft.name.trim()) throw new IntegrationFieldError("integration-name", "Enter a name for this integration.");
  if (draft.transport === "stdio") {
    if (!draft.command.trim()) throw new IntegrationFieldError("integration-command", "Enter the executable to run.");
    if (!draft.trustedCommand) throw new IntegrationFieldError("integration-command-trust", "Review and approve this command before connecting.");
  } else {
    let url: URL;
    try { url = new URL(draft.url.trim()); } catch { throw new IntegrationFieldError("integration-url", "Enter a complete MCP server URL."); }
    const local = isMcpLoopbackHost(url.hostname);
    if (url.protocol !== "https:" && !(url.protocol === "http:" && local))
      throw new IntegrationFieldError("integration-url", "Use HTTPS, or HTTP on localhost.");
    if (url.username || url.password || draft.url.trim().includes("#") || url.port === "0")
      throw new IntegrationFieldError("integration-url", "Enter a URL without credentials or fragments, using a port above zero.");
    const credentialKeys = ["token", "api_key", "apikey", "key", "secret", "password", "authorization", "access_token"];
    if ([...url.searchParams.keys()].some(key => credentialKeys.includes(key.toLowerCase())))
      throw new IntegrationFieldError("integration-url", "Keep credentials in the secret fields, not the URL.");
  }
  const result: McpIntegrationInput = {
    id: draft.id, catalogId: draft.catalogId, icon: draft.icon, name: draft.name.trim(), description: draft.description.trim(),
    transport: draft.transport, enabled: draft.enabled,
    command: draft.transport === "stdio" ? draft.command.trim() : "",
    args: draft.transport === "stdio" ? draft.args.split(/\r?\n/).filter(line => line.trim()) : [],
    cwd: draft.transport === "stdio" ? draft.cwd.trim() || null : null,
    url: draft.transport === "http" ? draft.url.trim() : "",
  };
  if (draft.secret) result.secret = draft.secret;
  else if (draft.removeSecret) result.secret = "";
  if (draft.replaceEnv) result.env = integrationSecretValues(draft.env, "env");
  if (draft.replaceHeaders) result.headers = integrationSecretValues(draft.headers, "headers");
  return result;
}
export function integrationStatusLabel(status: McpIntegrationStatus) {
  return ({ disabled: "Disabled", notConnected: "Not checked", connecting: "Connecting", ready: "Ready", error: "Connection failed", needsAuth: "Authorization required" })[status] || "Not checked";
}

export interface IntegrationCheckResult {
  integration: McpIntegration;
  failure?: string;
}
/** A successful save remains successful even when the subsequent handshake fails. */
export async function checkSavedIntegration(
  saved: McpIntegration,
  check: (id: string) => Promise<McpIntegration>,
  list: () => Promise<McpIntegration[]>,
): Promise<IntegrationCheckResult> {
  try { return {integration: await check(saved.id)}; }
  catch (error) {
    const failure = error instanceof Error ? error.message : String(error);
    try {
      const current = (await list()).find(item => item.id === saved.id);
      if (current) return {integration: current, failure};
    } catch { /* Keep the original check failure if state refresh also fails. */ }
    return {integration: {...saved, status: "error", error: failure, tools: []}, failure};
  }
}
