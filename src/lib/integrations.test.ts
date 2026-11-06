import { describe, expect, it } from "vitest";
import { integrationDraft, integrationInput, integrationCredentialsDraft, integrationCredentialsInput, integrationSecretValues, integrationStatusLabel, checkSavedIntegration, canSearchIntegrationRegistry, pluginMarketplaceTarget, type McpIntegration } from "./integrations";

it("routes discovered marketplace plugins to exact package review while retaining custom MCP setup", () => {
  const entry = {id:"marketplace:opaque",name:"Readable plugin",description:"Metadata",marketplace:{sourceId:"custom-market",entryId:"nested/plugin",revision:"a".repeat(64)}};
  expect(pluginMarketplaceTarget(entry)).toEqual({sourceId:"custom-market",id:"nested/plugin",revision:"a".repeat(64)});
  expect(pluginMarketplaceTarget({...entry,marketplace:undefined})).toBeNull();
  for (const marketplace of [{...entry.marketplace,revision:"changed"},{...entry.marketplace,sourceId:""},{...entry.marketplace,entryId:""}])
    expect(() => pluginMarketplaceTarget({...entry,marketplace})).toThrow("Search its marketplace again");
});

it("waits for three trimmed Unicode characters before registry search", () => {
  for (const query of ["", " ", "r", "re", " re ", "é", "你好", "😀😀"])
    expect(canSearchIntegrationRegistry(query)).toBe(false);
  for (const query of ["rea", " rea ", "你好啊", "😀😀😀"])
    expect(canSearchIntegrationRegistry(query)).toBe(true);
});

const saved: McpIntegration = {
  id: "example", name: "Example", description: "Find project information", transport: "http", command: "", args: [],
  url: "https://example.com/mcp", enabled: true, hasSecret: true, envNames: ["PRIVATE_KEY"], headerNames: ["X-Private-Key"],
  status: "ready", tools: [],
};

describe("integration editor", () => {
  it("never reads credentials back into an edit draft and preserves untouched credentials", () => {
    const draft = integrationDraft({...saved, secret: "super-secret-value", env: {PRIVATE_KEY: "super-secret-value"}} as McpIntegration);
    expect(draft.secret).toBe("");
    expect(draft.env).toEqual([]);
    expect(draft.headers).toEqual([]);
    const input = integrationInput(draft);
    expect(input).not.toHaveProperty("secret");
    expect(input).not.toHaveProperty("env");
    expect(input).not.toHaveProperty("headers");
    expect(JSON.stringify(draft)).not.toContain("super-secret-value");
  });
  it("distinguishes an explicit removal from leaving the saved credential unchanged", () => {
    const draft = integrationDraft(saved);
    expect(integrationInput({...draft, removeSecret: true}).secret).toBe("");
    expect(integrationInput({...draft, secret: "replacement"}).secret).toBe("replacement");
    expect(integrationInput({...draft, replaceHeaders: true, headers: []}).headers).toEqual({});
    expect(integrationInput({...draft, replaceEnv: true, env: []}).env).toEqual({});
  });
  it("retains catalog identity through setup and later edits", () => {
    const draft = integrationDraft({id: "official/example", name: "Example", description: "Search examples", transport: "http", url: "https://example.com/mcp"});
    expect(draft.id).toBeUndefined();
    expect(integrationInput(draft).catalogId).toBe("official/example");
    expect(integrationInput(integrationDraft({...saved, catalogId: "official/example"})).catalogId).toBe("official/example");
  });
  it("requires explicit review before a local command can be connected", () => {
    const draft = integrationDraft();
    draft.name = "Local tools"; draft.command = "node"; draft.args = "script with spaces.mjs\n--mode\nlocal";
    expect(() => integrationInput(draft)).toThrow("Review and approve");
    const input = integrationInput({...draft, trustedCommand: true});
    expect(input.args).toEqual(["script with spaces.mjs", "--mode", "local"]);
    expect(input.command).toBe("node");
  });
  it("rejects unencrypted remote endpoints and credentials embedded in URLs", () => {
    for (const url of ["http://192.168.1.42/mcp", "http://example.com/mcp"])
      expect(() => integrationInput({...integrationDraft(saved), url})).toThrow("Use HTTPS");
    for (const url of ["https://user:password@example.com/mcp", "https://example.com/mcp#token", "http://localhost:0/mcp"])
      expect(() => integrationInput({...integrationDraft(saved), url})).toThrow("without credentials");
    for (const url of ["https://example.com/mcp", "http://localhost:5000/mcp", "http://127.0.0.1:5000/mcp", "http://127.0.0.2:5000/mcp", "http://[::1]:5000/mcp"])
      expect(integrationInput({...integrationDraft(saved), url}).url).toBe(url);
  });
  it("allows non-secret query parameters but rejects native credential key names", () => {
    const url = "https://example.com/mcp?transportVersion=2025-06-18&region=eu";
    expect(integrationInput({...integrationDraft(saved), url}).url).toBe(url);
    for (const key of ["token", "API_KEY", "apikey", "key", "secret", "password", "authorization", "access_token", "%61pi_key"])
      expect(() => integrationInput({...integrationDraft(saved), url: `https://example.com/mcp?${key}=value`})).toThrow("Keep credentials in the secret fields");
    expect(() => integrationInput({...integrationDraft(saved), url: "https://example.com/mcp#"})).toThrow("without credentials or fragments");
  });
  it("rejects duplicate or malformed secret names and HTTP line injection", () => {
    expect(() => integrationSecretValues([{name: "X-Key", value: "1"}, {name: "x-key", value: "2"}], "headers")).toThrow("duplicate");
    expect(() => integrationSecretValues([{name: "bad key", value: "1"}], "env")).toThrow("variable name");
    expect(() => integrationSecretValues([{name: "X-Key", value: "ok\r\nInjected: yes"}], "headers")).toThrow("line breaks");
    expect(() => integrationSecretValues([{name: "Mcp-Session-Id", value: "session"}], "headers")).toThrow("managed by the MCP");
    expect(integrationSecretValues([{name: "TOKEN", value: "secret"}], "env")).toEqual({TOKEN: "secret"});
  });
  it("does not label untested or disabled connections as ready", () => {
    expect(integrationStatusLabel("notConnected")).toBe("Not checked");
    expect(integrationStatusLabel("disabled")).toBe("Disabled");
    expect(integrationStatusLabel("ready")).toBe("Ready");
  });
});


describe("connection check recovery", () => {
  it("refreshes authentication state when the native check rejects", async () => {
    const needsAuth = {...saved, status: "needsAuth" as const, error: "Authentication required"};
    const result = await checkSavedIntegration(saved, async () => { throw new Error("Authentication required"); }, async () => [needsAuth]);
    expect(result.integration).toEqual(needsAuth);
    expect(result.failure).toBe("Authentication required");
  });
  it("shows the saved connection's failure state immediately", async () => {
    const failed = {...saved, status: "error" as const, error: "Connection refused", tools: []};
    const result = await checkSavedIntegration(saved, async () => { throw new Error("Handshake failed"); }, async () => [failed]);
    expect(result.integration).toEqual(failed);
    expect(result.failure).toBe("Handshake failed");
  });
  it("does not report readiness if check and refresh both fail", async () => {
    const result = await checkSavedIntegration(saved, async () => { throw new Error("Provider connection unavailable"); }, async () => { throw new Error("State unavailable"); });
    expect(result.integration.id).toBe(saved.id);
    expect(result.integration.status).toBe("error");
    expect(result.integration.error).toBe("Provider connection unavailable");
    expect(result.failure).toBe("Provider connection unavailable");
  });
});


it("public connection credentials are an isolated patch with no recipe or identity edits", () => {
  const installed: McpIntegration = {...saved, transport:"http", url:"https://service.example/mcp", envNames:[], headerNames:["X-Service-Key"],hasSecret:true};
  const draft = integrationCredentialsDraft(installed);
  expect(draft.secret).toBe("");expect(draft.headers).toEqual([{name:"X-Service-Key",value:""}]);
  expect(integrationCredentialsInput(draft)).toEqual({id:installed.id});
  draft.secret="replacement";draft.headers[0].value="header-replacement";
  expect(integrationCredentialsInput(draft)).toEqual({id:installed.id,secret:"replacement",headers:{"X-Service-Key":"header-replacement"}});
  draft.secret="";draft.removeSecret=true;draft.headers[0]={...draft.headers[0],value:"",clear:true};
  expect(integrationCredentialsInput(draft)).toEqual({id:installed.id,secret:"",headers:{"X-Service-Key":""}});
  draft.headers[0]={...draft.headers[0],value:"unsafe\r\nheader",clear:false};
  expect(()=>integrationCredentialsInput(draft)).toThrow("cannot contain line breaks");
});

it("stdio credential edits preserve untouched declared environment variables", () => {
  const draft=integrationCredentialsDraft({...saved,transport:"stdio",envNames:["TOKEN","ORGANIZATION"],headerNames:[]});
  draft.env[0].value="new-token";
  expect(integrationCredentialsInput(draft)).toEqual({id:saved.id,env:{TOKEN:"new-token"}});
  draft.env[0]={...draft.env[0],value:"",clear:true};
  expect(integrationCredentialsInput(draft)).toEqual({id:saved.id,env:{TOKEN:""}});
});
