import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { api } from "./lib/bridge";
import type { AgentSkill } from "./lib/agent";
import { Icon, type IconName } from "./icons";
import { useAppTransfers } from "./lib/transfers";
import { Disclosure } from "./Disclosure";
import { ChatMarkdown } from "./ChatMarkdown";
import { copyText } from "./lib/remoteChatTransport";
import { extensionsApi, extensionFilters, matchesExtensionFilter, connectionCanEdit, installedPackageKey, packageForInstalledId, type ExtensionFilter, type ExtensionOrigin } from "./lib/extensions";
import { reportFieldError } from "./FieldErrors";
import { Spinner } from "./Spinner";
import { Button, Empty, Field, Modal, Select, Switch, number } from "./ui";
import {
  integrationDraft, integrationInput, integrationStatusLabel, isMcpLoopbackHost, checkSavedIntegration, IntegrationFieldError, canSearchIntegrationRegistry,
  type IntegrationCatalogEntry, type IntegrationDraft, type IntegrationSecretRow, type McpIntegration, type IntegrationCheckResult,
} from "./lib/integrations";
import { MarketplaceManager } from "./MarketplaceManager";
import { CatalogHeader, CatalogItemMenu } from "./CatalogControls";
import { CatalogSettings } from "./CatalogSettings";
import { useIntegrationProbes } from "./lib/useIntegrationProbes";
import { marketplaceApi, marketplaceIcon, reportTransfer, type MarketplaceEntry, type MarketplaceSource } from "./lib/marketplaces";
import "./integrations.css";

type InstalledSkill = AgentSkill & {removable?: boolean; builtin?: boolean; availability?: string; requirement?: string; enabled?: boolean; displayName?: string; shortDescription?: string; icon?: string | null; content?: string; files?: string[]};
export type PluginSection = "plugins" | "skills";
export type PluginNavigation = {section: PluginSection; selectedId?: string};

const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);
const needsSignIn = (result: IntegrationCheckResult) => result.integration.status === "needsAuth" && (!result.failure || /authenticat|authoriz|sign[ -]?in|\b401\b/i.test(result.failure));
const openLink = (url?: string) => url && /^https:\/\//i.test(url) ? url : undefined;
const skillName = (skill: InstalledSkill) => skill.displayName || ({"create-skill": "Create skill", "create-plugin": "Create plugin", "install-skill": "Install skill", "review-agent": "Review agent", "hstudio-docs": "hStudio Docs", "image-generation": "Image generation"}[skill.name] || skill.name);

function skillIcon(skill: AgentSkill): IconName {
  const icons: Record<string, IconName> = {"create-skill": "compose", "create-plugin": "blocks", "install-skill": "download", "review-agent": "check", "hstudio-docs": "help", "image-generation": "image"};
  return skill.id.startsWith("builtin:") ? icons[skill.id.slice(8)] || "file" : "file";
}

const packageName = (entry: MarketplaceEntry) => entry.displayName || entry.name;
const shortDescription = (value?: string) => (value || "").replace(/\s+/g, " ").trim();
const packageRecipe = (entry: MarketplaceEntry) => Object.fromEntries(Object.entries(entry.review).filter(([key]) => !["content", "readme", "hasContent"].includes(key)));
const reviewRecords = (value: unknown): Record<string, unknown>[] => Array.isArray(value) ? value.filter((item): item is Record<string, unknown> => !!item && typeof item === "object" && !Array.isArray(item)) : [];
const recordText = (record: Record<string, unknown>, field: string) => typeof record[field] === "string" ? record[field] as string : "";
const packageContent = (entry: MarketplaceEntry) => typeof entry.review.content === "string" ? entry.review.content : typeof entry.review.readme === "string" ? entry.review.readme : "";

async function probePluginConnection(id: string): Promise<McpIntegration> {
  try { return await api.integrationsProbe(id); }
  catch (error) {
    // Expected handshake failures also update the native connection's state.
    // Preserve needsAuth so the user gets Sign in, rather than a generic error.
    try {
      const current = (await api.integrationsList()).find(item => item.id === id);
      if (current && ["needsAuth", "error", "disabled"].includes(current.status)) return current;
    } catch { /* Keep the original connection error. */ }
    throw error;
  }
}

function connectionView(item: McpIntegration, checking: boolean) {
  const connecting = item.enabled && (item.status === "connecting" || (checking && item.status === "notConnected"));
  return {
    connecting,
    signIn: item.enabled && !connecting && item.status === "needsAuth" && item.transport === "http",
    failed: item.enabled && !connecting && item.status === "error",
    status: !item.enabled ? "Disabled" : connecting ? "Connecting…" : integrationStatusLabel(item.status),
  };
}

function ConnectionStatus({item, checking = false}: {item: McpIntegration; checking?: boolean}) {
  const view = connectionView(item, checking);
  return <div className={`plugin-connection-state${item.enabled && item.status === "ready" ? " success" : view.failed ? " error" : ""}`} role="status">
    {view.connecting ? <Spinner/> : <Icon name={!item.enabled ? "disabled" : item.status === "ready" ? "check" : view.failed ? "alert" : "plug"}/>}<span>{view.status}</span>
  </div>;
}

function PluginConnectionCard({item, checking = false, busy = false, onOpen}: {item: McpIntegration; checking?: boolean; busy?: boolean; onOpen: () => void}) {
  return <div className="plugin-connection-card plugin-connection-card-interactive" role="button" aria-label={`Open ${item.name} connection`} aria-disabled={busy || undefined} tabIndex={busy ? -1 : 0}
    onClick={() => { if (!busy) onOpen(); }} onKeyDown={event => { if (!busy && ["Enter", " "].includes(event.key)) { event.preventDefault(); onOpen(); } }}>
    <div className="plugin-connection-copy"><h4>{item.name}</h4><ConnectionStatus item={item} checking={checking}/></div>
    <Icon name="chevron"/>
  </div>;
}

function PluginConnection({item, checking = false, busy = false, onAuthenticate, onEnable, title}: {
  item: McpIntegration; checking?: boolean; busy?: boolean; title?: string;
  onAuthenticate?: () => void; onEnable?: () => void;
}) {
  const view = connectionView(item, checking);
  return <section className="plugin-connection-info" aria-label={`Connection to ${item.name}`}>
    {title && <h4>{title}</h4>}
    <div className="plugin-connection-info-row"><ConnectionStatus item={item} checking={checking}/>
      {view.signIn && onAuthenticate && <Button small icon="external" disabled={busy} onClick={onAuthenticate}>Sign in</Button>}
      {!item.enabled && onEnable && <Button small disabled={busy} onClick={onEnable}>Enable connection</Button>}
    </div>
    {view.failed && item.error && <p className="plugin-connection-error">{item.error}</p>}
    {item.enabled && !!item.tools.length && <section className="plugin-connection-tools"><h3>Tools</h3>{item.tools.map(tool => <div className="integration-tool" key={tool.name}><div><code>{tool.name}</code>{tool.readOnly && <span>Read only</span>}</div>{tool.description && <p>{tool.description}</p>}</div>)}</section>}
  </section>;
}

function ExtensionCard({name, description, icon, installed, enabled = true, supported = true, pending, onOpen, onInstall, onToggle, onUninstall, uninstallReason, busy}: {
  name: string; description: string; icon: ReactNode; installed?: boolean; enabled?: boolean;
  supported?: boolean; pending?: boolean; onOpen: () => void; onInstall?: () => void;
  onToggle?: () => void; onUninstall?: () => void; uninstallReason?: string; busy?: boolean;
}) {
  return <div className={`plugin-catalog-card${installed && !enabled ? " is-disabled" : ""}`} role="button" tabIndex={0} aria-label={`Open ${name}`} onClick={onOpen}
    onKeyDown={event => { if (event.target === event.currentTarget && ["Enter", " "].includes(event.key)) { event.preventDefault(); onOpen(); } }}>
    <div className="plugin-card-icon">{icon}</div><div className="plugin-card-copy"><h3>{name}</h3><p>{shortDescription(description)}</p></div>
    {pending ? <span className="plugin-card-marker" role="status" aria-label="Installing"><Spinner/></span>
      : installed ? <span className="plugin-card-action"><CatalogItemMenu label={`Actions for ${name}`} items={[{id: "enabled", label: enabled ? "Disable" : "Enable", icon: enabled ? "disabled" : "check", disabled: !onToggle || busy, reason: busy ? "Wait for the update to finish." : undefined, onSelect: () => onToggle?.()}, {id: "uninstall", label: "Uninstall", icon: "trash", disabled: !onUninstall || !!uninstallReason || busy, reason: busy ? "Wait for the update to finish." : uninstallReason, danger: true, onSelect: () => onUninstall?.()}]}/></span>
      : supported && onInstall ? <span className="plugin-card-action" onClick={event => event.stopPropagation()} onKeyDown={event => event.stopPropagation()}><Button small icon="plus" ariaLabel={`Install ${name}`} title={`Install ${name}`} onClick={onInstall}/></span>
      : <span className="plugin-card-marker" aria-label="See details"><Icon name="info"/></span>}
  </div>;
}

function ExtensionIdentity({icon, description}: {icon: ReactNode; description: string}) {
  return <div className="extension-detail-identity"><div className="plugin-card-icon">{icon}</div><p>{description}</p></div>;
}

function SecretRows({kind, rows, onChange}: {
  kind: "env" | "headers"; rows: IntegrationSecretRow[]; onChange: (rows: IntegrationSecretRow[]) => void;
}) {
  const label = kind === "env" ? "variable" : "header";
  return <div id={`integration-${kind}`} className="integration-secret-rows">
    {rows.map((row, index) => <div className="integration-secret-row" key={index}>
      <input className="text-input" aria-label={`${label} ${index + 1} name`} placeholder={kind === "env" ? "VARIABLE_NAME" : "Header name"}
        value={row.name} autoComplete="off" spellCheck={false}
        onChange={event => onChange(rows.map((item, i) => i === index ? {...item, name: event.target.value} : item))}/>
      <input className="text-input" type="password" aria-label={`${label} ${index + 1} value`} placeholder="Value"
        value={row.value} autoComplete="new-password" spellCheck={false}
        onChange={event => onChange(rows.map((item, i) => i === index ? {...item, value: event.target.value} : item))}/>
      <Button small icon="close" ariaLabel={`Remove ${label} ${index + 1}`} title={`Remove ${label}`}
        onClick={() => onChange(rows.filter((_, i) => i !== index))}/>
    </div>)}
    <Button small icon="plus" onClick={() => onChange([...rows, {name: "", value: ""}])}>Add {label}</Button>
  </div>;
}

function IntegrationEditor({draft, setDraft, busy, onSave, onClose, onDelete, onChooseIcon, connection, checking, onAuthenticate, onBack, backLabel}: {
  draft: IntegrationDraft; setDraft: (draft: IntegrationDraft) => void; busy: boolean;
  onSave: () => void; onClose: () => void; onDelete?: () => void; onChooseIcon: () => void;
  connection?: McpIntegration; checking?: boolean; onAuthenticate?: () => void; onBack?: () => void; backLabel?: string;
}) {
  const change = <K extends keyof IntegrationDraft>(field: K, value: IntegrationDraft[K]) => setDraft({...draft, [field]: value});
  return <Modal title={draft.id ? "Edit plugin" : "Add MCP server"} onBack={onBack} backLabel={backLabel} backDisabled={busy}
    onClose={() => { if (!busy) onClose(); }} className="integration-editor"
    footer={<>{onDelete && <Button small icon="trash" variant="danger integration-remove-control" disabled={busy} onClick={onDelete}>Remove</Button>}<Button disabled={busy} onClick={onClose}>Cancel</Button><Button variant="primary" busy={busy}
      disabled={draft.transport === "stdio" && !draft.trustedCommand} disabledReason="Review and approve the local command first."
      onClick={onSave} validate>{draft.enabled ? "Save and check" : "Save plugin"}</Button></>}>
    <fieldset className="integration-editor-fields" disabled={busy}>
      <div className="plugin-editor-identity"><div className="plugin-editor-icon-controls"><button type="button" className="plugin-editor-icon" aria-label="Choose plugin icon" onClick={onChooseIcon}>{marketplaceIcon(draft.icon) ? <img src={marketplaceIcon(draft.icon)} alt=""/> : <Icon name="plug"/>}<span><Icon name="edit"/></span></button>{draft.icon && <button type="button" className="plugin-icon-reset" onClick={() => change("icon", "")}>Reset</button>}</div>
        <Field label="Name"><input id="integration-name" className="text-input" value={draft.name} maxLength={80} required
          onChange={event => change("name", event.target.value)} autoComplete="off"/></Field></div>
      <Field label="Description" help="Helps the agent choose when to use this plugin.">
        <input id="integration-description" className="text-input" value={draft.description} maxLength={1000}
          onChange={event => change("description", event.target.value)}/>
      </Field>
      <Field label="Connection"><Select id="integration-transport" value={draft.transport}
        onChange={event => setDraft({...draft, transport: event.target.value as IntegrationDraft["transport"], trustedCommand: false})}>
        <option value="stdio">Local process · stdio</option><option value="http">Server URL · HTTP</option>
      </Select></Field>
      {draft.transport === "stdio" ? <>
        <Field label="Command" help={["npx", "npx.cmd"].includes(draft.command.trim()) ? "hStudio provides Node.js for this npx command." : "The executable to start on this computer."}><input id="integration-command" className="text-input integration-code-input"
          value={draft.command} required spellCheck={false} autoComplete="off" placeholder="npx"
          onChange={event => setDraft({...draft, command: event.target.value, trustedCommand: false})}/></Field>
        <Field label="Arguments" help="One argument per line. Spaces within a line are preserved.">
          <textarea id="integration-arguments" className="text-input integration-code-input" value={draft.args} rows={3} spellCheck={false}
            onChange={event => setDraft({...draft, args: event.target.value, trustedCommand: false})}/>
        </Field>
        <label className="integration-trust" id="integration-command-trust">
          <input type="checkbox" checked={draft.trustedCommand} onChange={event => change("trustedCommand", event.target.checked)}/>
          <span>I trust this command and allow hStudio to run it on this computer.</span>
        </label>
      </> : <>
        <Field label="MCP server URL" help="Use HTTPS for remote servers. Localhost can use HTTP.">
          <input id="integration-url" className="text-input" value={draft.url} type="url" required placeholder="https://example.com/mcp" spellCheck={false} autoComplete="off"
            onChange={event => change("url", event.target.value)}/>
        </Field>
        <Field label="Bearer token" help={draft.hasSecret ? "A token is saved. A blank field keeps it only when the server stays the same." : "Optional. Use the token supplied by the service."}>
          <input id="integration-token" className="text-input" type="password" value={draft.secret} autoComplete="new-password" spellCheck={false}
            placeholder={draft.hasSecret ? "Saved token" : "Optional"} onChange={event => setDraft({...draft, secret: event.target.value, removeSecret: false})}/>
        </Field>
        {draft.hasSecret && !draft.secret && <label className="integration-trust integration-token-remove">
          <input type="checkbox" checked={draft.removeSecret} onChange={event => change("removeSecret", event.target.checked)}/><span>Remove saved token</span>
        </label>}
      </>}
      {draft.setupNotes && <p className="form-help integration-setup-notes">{draft.setupNotes}</p>}
      <Disclosure summary="Additional settings" className="integration-additional" defaultOpen={!draft.id && (draft.env.length > 0 || draft.headers.length > 0)}>
        {draft.transport === "stdio" ? <>
          <Field label="Working folder" help="Optional. An absolute folder path on this computer."><input id="integration-cwd" className="text-input"
            value={draft.cwd} spellCheck={false} onChange={event => change("cwd", event.target.value)}/></Field>
          <div className="integration-secret-heading"><h3>Environment variables</h3>
            {!!draft.id && <Switch label="Replace saved environment variables" checked={draft.replaceEnv} onChange={() => change("replaceEnv", !draft.replaceEnv)}/>}</div>
          {draft.id && !draft.replaceEnv ? <p className="form-help">{draft.envNames.length ? `Saved: ${draft.envNames.join(", ")}. Re-enter values if you change the command.` : "No saved variables."}</p>
            : <><p className="form-help">{draft.id ? "This list replaces the saved variables. An empty list removes them." : "Add variables required by the server. Values are stored privately."}</p>
              <SecretRows kind="env" rows={draft.env} onChange={rows => change("env", rows)}/></>}
        </> : <>
          <div className="integration-secret-heading"><h3>HTTP headers</h3>
            {!!draft.id && <Switch label="Replace saved headers" checked={draft.replaceHeaders} onChange={() => change("replaceHeaders", !draft.replaceHeaders)}/>}</div>
          {draft.id && !draft.replaceHeaders ? <p className="form-help">{draft.headerNames.length ? `Saved: ${draft.headerNames.join(", ")}. Re-enter values if you change the server.` : "No saved headers."}</p>
            : <><p className="form-help">{draft.id ? "This list replaces the saved headers. An empty list removes them." : "Add headers required by the service. Values are stored privately."}</p>
              <SecretRows kind="headers" rows={draft.headers} onChange={rows => change("headers", rows)}/></>}
        </>}
      </Disclosure>
      {!draft.id && <div className="integration-availability"><div><h3>Available to chats</h3><p>Allow the agent to discover and use this plugin.</p></div>
        <Switch label="Available to chats" checked={draft.enabled} onChange={() => change("enabled", !draft.enabled)}/></div>}
      {connection && <PluginConnection item={connection} checking={checking} busy={busy} title="Connection" onAuthenticate={onAuthenticate}/>}
    </fieldset>
  </Modal>;
}

export function Integrations({native = true, onNotify, requestedCatalogId, onSetupRequestHandled, sidebarOpen = true, section, onNavigate, onCreate, appVersion}: {
  native?: boolean; onNotify: (text: string, error?: boolean) => void;
  requestedCatalogId?: string | null; onSetupRequestHandled?: () => void;
  sidebarOpen?: boolean; section?: PluginSection; onNavigate?: (next: {section: PluginSection}) => void; onCreate?: (kind: "skill" | "plugin") => void; appVersion?: string;
}) {
  const transfers = useAppTransfers();
  const transferPending = (id: string) => transfers.some(transfer => transfer.id === id && !["completed", "failed"].includes(transfer.state));
  const [localSection, setLocalSection] = useState<PluginSection>("plugins");
  const [localSelectedId, setLocalSelectedId] = useState<string | undefined>();
  const activeSection = section || localSection;
  const activeSelectedId = localSelectedId;
  const navigate = (next: PluginNavigation) => {
    setLocalSelectedId(next.selectedId);
    if (!next.selectedId) { setLocalSection(next.section); onNavigate?.({section: next.section}); }
  };
  const [filters, setFilters] = useState<Record<PluginSection, ExtensionFilter>>({plugins: "all", skills: "all"});
  const activeFilter = filters[activeSection];
  const setFilter = (value: ExtensionFilter) => setFilters(current => ({...current, [activeSection]: value}));
  const [catalogSettingsOpen, setCatalogSettingsOpen] = useState(false);
  const [installedPackages, setInstalledPackages] = useState<MarketplaceEntry[]>([]);
  const [uninstallingPackage, setUninstallingPackage] = useState<MarketplaceEntry | null>(null);
  const [marketplaceOpen, setMarketplaceOpen] = useState(false);
  const [marketplaceAdding, setMarketplaceAdding] = useState(false);
  const [sources, setSources] = useState<MarketplaceSource[]>([]);
  const [marketEntries, setMarketEntries] = useState<MarketplaceEntry[]>([]);
  const [marketCursors, setMarketCursors] = useState<Record<string, string>>({});
  const [marketRefresh, setMarketRefresh] = useState(0);
  const [reviewEntry, setReviewEntry] = useState<MarketplaceEntry | null>(null);
  const [packageDetailLoading, setPackageDetailLoading] = useState(false);
  const [packageDetailError, setPackageDetailError] = useState<string | null>(null);
  const [packageDetailRetry, setPackageDetailRetry] = useState(0);
  const inspectedEntries = useRef(new Map<string, MarketplaceEntry>());
  const [trustedEntry, setTrustedEntry] = useState(false);
  const [connectionDetailsId, setConnectionDetailsId] = useState<string | null>(null);
  const [connectionParent, setConnectionParent] = useState<MarketplaceEntry | null>(null);
  const authenticationReturn = useRef<{id: string; parent: MarketplaceEntry | null} | null>(null);
  const [catalogDetails, setCatalogDetails] = useState<IntegrationCatalogEntry | null>(null);
  const [skillDetailLoading, setSkillDetailLoading] = useState(false);
  const [skillDetailError, setSkillDetailError] = useState<string | null>(null);
  const [skillDetailRetry, setSkillDetailRetry] = useState(0);
  const [packageDetails, setPackageDetails] = useState<MarketplaceEntry | null>(null);
  const [skillDetails, setSkillDetails] = useState<InstalledSkill | null>(null);
  const [skillParent, setSkillParent] = useState<MarketplaceEntry | null>(null);
  const [imageProvider, setImageProvider] = useState<{baseUrl: string; modelId: string; hasApiKey: boolean; apiKey: string; removeKey: boolean} | null>(null);
  const openedSelection = useRef<string | undefined>(undefined);
  const [items, setItems] = useState<McpIntegration[]>([]);
  const [catalog, setCatalog] = useState<IntegrationCatalogEntry[]>([]);
  const [skills, setSkills] = useState<InstalledSkill[]>([]);
  const [skillsLoading, setSkillsLoading] = useState(true);
  const [skillsError, setSkillsError] = useState<string | null>(null);
  const [importingSkill, setImportingSkill] = useState<string | null>(null);
  const [trustedSkill, setTrustedSkill] = useState(false);
  const [removingSkill, setRemovingSkill] = useState<InstalledSkill | null>(null);
  const skillEpoch = useRef(0);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [searchLoading, setSearchLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [searchRetry, setSearchRetry] = useState(0);
  const searchEpoch = useRef(0);
  const catalogContext = useRef("");
  const [draft, setDraft] = useState<IntegrationDraft | null>(null);
  const [installing, setInstalling] = useState<IntegrationCatalogEntry | null>(null);
  const [trustedInstall, setTrustedInstall] = useState(false);
  const [deleting, setDeleting] = useState<McpIntegration | null>(null);
  const [authentication, setAuthentication] = useState<{item: McpIntegration; clientId: string; authorizationUrl?: string; waiting: boolean} | null>(null);
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const mounted = useRef(true), epoch = useRef(0);
  const pending = useRef(new Set<string>());
  const requestedSetup = useRef(requestedCatalogId);
  const openingSetup = useRef<string | null>(null);
  const setupHandled = useRef(onSetupRequestHandled);
  requestedSetup.current = requestedCatalogId;
  setupHandled.current = onSetupRequestHandled;
  const replace = (item: McpIntegration) => {
    if (mounted.current) {
      epoch.current++;
      setItems(current => current.some(existing => existing.id === item.id) ? current.map(existing => existing.id === item.id ? item : existing) : [...current, item]);
    }
    window.dispatchEvent(new Event("hstudio-integrations-changed"));
  };
  const refresh = useCallback(async () => {
    if (!native) { setLoading(false); return; }
    const request = ++epoch.current;
    try {
      const [connections, available, packages] = await Promise.all([api.integrationsList(), api.integrationsCatalog(), extensionsApi.installedPackages()]);
      if (mounted.current && request === epoch.current) { setItems(connections); setCatalog(available); setInstalledPackages(packages.filter(entry => (entry.kind === "plugins" || entry.kind === "skills") && entry.installed)); setLoadError(null); }
    } catch (error) { if (mounted.current && request === epoch.current) setLoadError(errorText(error)); }
    finally { if (mounted.current && request === epoch.current) setLoading(false); }
  }, [native]);
  const refreshSkills = useCallback(async () => {
    if (!native) { setSkillsLoading(false); return; }
    const request = ++skillEpoch.current;
    try {
      const available = await api.integrationSkills();
      if (mounted.current && request === skillEpoch.current) { setSkills(available); setSkillsError(null); }
    } catch (error) { if (mounted.current && request === skillEpoch.current) setSkillsError(errorText(error)); }
    finally { if (mounted.current && request === skillEpoch.current) setSkillsLoading(false); }
  }, [native]);
  useEffect(() => {
    mounted.current = true;
    void refresh(); void refreshSkills();
    const timer = window.setInterval(() => { if (!pending.current.size) { void refresh(); void refreshSkills(); } }, 15000);
    return () => { mounted.current = false; epoch.current++; skillEpoch.current++; window.clearInterval(timer); };
  }, [refresh, refreshSkills]);
  useEffect(() => {
    if (!requestedCatalogId) { openingSetup.current = null; return; }
    if (loading || openingSetup.current === requestedCatalogId) return;
    const requested = requestedCatalogId;
    openingSetup.current = requested;
    const current = () => mounted.current && requestedSetup.current === requested;
    const openEntry = (entry: IntegrationCatalogEntry) => {
      if (!current()) return;
      if (entry.supported === false || entry.manualSetup) {
        setCatalog(entries => entries.some(item => item.id === entry.id) ? entries : [entry, ...entries]);
        setQuery("");
        onNotify("Open this plugin's setup guide to configure it.");
      } else {
        entry.installable ? setInstalling(entry) : setDraft(integrationDraft(entry));
        setTrustedInstall(false);
      }
    };
    const existing = items.find(item => item.id === requested);
    const entry = catalog.find(item => item.id === requested);
    if (existing) {
      if (existing.status === "needsAuth" && existing.transport === "http") setAuthentication({item: existing, clientId: "", waiting: false});
      else if (!connectionCanEdit(existing, installedPackages, sources)) setConnectionDetailsId(existing.id);
      else setDraft(integrationDraft(existing));
      setupHandled.current?.();
    } else if (entry) {
      openEntry(entry); setupHandled.current?.();
    } else {
      // Resolve only metadata the user/agent already discovered. The backend
      // performs a cache lookup here; this does not search or install anything.
      void api.integrationCatalogEntry(requested).then(openEntry).catch(error => {
        if (current()) onNotify(errorText(error), true);
      }).finally(() => { if (current()) setupHandled.current?.(); });
    }
  }, [requestedCatalogId, loading, catalog, items, onNotify]);
  const refreshSources = useCallback(async () => {
    if (!native) return;
    try { const values = await marketplaceApi.list(); if (mounted.current) setSources(values); }
    catch (error) { if (mounted.current) setSearchError(errorText(error)); }
  }, [native]);
  useEffect(() => { void refreshSources(); }, [refreshSources]);
  const isSearching = !!query.trim();
  useEffect(() => {
    const changed = () => { if (!pending.current.size) { void refresh(); void refreshSkills(); } };
    const sourcesChanged = () => { changed(); void refreshSources(); setMarketRefresh(value => value + 1); };
    window.addEventListener("hstudio-integrations-changed", changed);
    window.addEventListener("hstudio-marketplaces-changed", sourcesChanged);
    return () => { window.removeEventListener("hstudio-integrations-changed", changed); window.removeEventListener("hstudio-marketplaces-changed", sourcesChanged); };
  }, [refresh, refreshSkills, refreshSources]);
  const sourceMatches = (source: MarketplaceSource) => isSearching || activeFilter === "all" || (activeFilter === "public" && source.builtin) || (activeFilter === "custom" && !source.builtin);
  const sourceKey = sources.filter(source => source.kind === activeSection && source.enabled && sourceMatches(source)).map(source => source.id).join("\n");
  useEffect(() => {
    const request = ++searchEpoch.current;
    const term = query.trim();
    const context = `${activeSection}\n${sourceKey}\n${term}`;
    if (catalogContext.current !== context) { setMarketEntries([]); catalogContext.current = context; }
    setMarketCursors({}); setSearchError(null);
    const ids = sourceKey ? sourceKey.split("\n") : [];
    if (!native || !ids.length) { setSearchLoading(false); return; }
    if (term && !canSearchIntegrationRegistry(term)) { setSearchLoading(false); return; }
    setSearchLoading(true);
    const timer = window.setTimeout(() => {
      void Promise.allSettled(ids.map(async id => ({id, page: await marketplaceApi.entries(activeSection, term, id)}))).then(results => {
        if (!mounted.current || request !== searchEpoch.current) return;
        const loaded = results.flatMap(result => result.status === "fulfilled" ? [result.value] : []);
        setMarketEntries(loaded.flatMap(result => result.page.entries));
        setMarketCursors(Object.fromEntries(loaded.filter(result => result.page.nextCursor).map(result => [result.id, result.page.nextCursor!])));
        const failures = results.flatMap((result, index) => result.status === "rejected" ? [`${sources.find(source => source.id === ids[index])?.name || "Marketplace"}: ${errorText(result.reason)}`] : []);
        if (failures.length) setSearchError(failures.join(" "));
      }).finally(() => {
        if (mounted.current && request === searchEpoch.current) setSearchLoading(false);
      });
    }, term ? 400 : 0);
    return () => { searchEpoch.current++; window.clearTimeout(timer); };
  }, [query, searchRetry, native, sourceKey, activeSection, marketRefresh]);
  useEffect(() => {
    if (!activeSelectedId) { openedSelection.current = undefined; return; }
    if (openedSelection.current === activeSelectedId) return;
    const connection = items.find(item => item.id === activeSelectedId);
    const skill = skills.find(item => item.id === activeSelectedId);
    const linked = packageForInstalledId(installedPackages, activeSelectedId);
    if (linked && (!skill || linked.kind === "skills")) { openedSelection.current = activeSelectedId; setPackageDetails(linked); }
    else if (connection) { openedSelection.current = activeSelectedId; if (!connectionCanEdit(connection, installedPackages, sources)) setConnectionDetailsId(connection.id); else setDraft(integrationDraft(connection)); }
    else if (skill) { openedSelection.current = activeSelectedId; setSkillDetails(skill); }
  }, [activeSelectedId, items, skills, installedPackages]);
  const inspectingEntry = reviewEntry || packageDetails;
  useEffect(() => {
    if (!inspectingEntry || !native) return;
    const entry = inspectingEntry, key = `${entry.sourceId}:${entry.id}`;
    const cached = inspectedEntries.current.get(key);
    if (cached?.revision === entry.revision) {
      if (!packageContent(entry) && packageContent(cached)) {
        const restoreContent = (current: MarketplaceEntry | null) => current?.sourceId === entry.sourceId && current.id === entry.id ? {...cached, ...current, review: cached.review} : current;
        setPackageDetails(restoreContent); setReviewEntry(restoreContent);
      }
      setPackageDetailLoading(false); setPackageDetailError(null); return;
    }
    let cancelled = false;
    setPackageDetailLoading(true); setPackageDetailError(null);
    void marketplaceApi.detail(entry).then(detail => {
      if (cancelled || !mounted.current) return;
      inspectedEntries.current.set(key, detail);
      const replaceDetail = (current: MarketplaceEntry | null) => current?.sourceId === entry.sourceId && current.id === entry.id ? detail : current;
      setPackageDetails(replaceDetail); setReviewEntry(replaceDetail);
    }).catch(error => { if (!cancelled && mounted.current) setPackageDetailError(errorText(error)); })
      .finally(() => { if (!cancelled && mounted.current) setPackageDetailLoading(false); });
    return () => { cancelled = true; };
  }, [inspectingEntry?.sourceId, inspectingEntry?.id, inspectingEntry?.revision, native, packageDetailRetry]);
  useEffect(() => {
    if (!skillDetails?.id || !native) return;
    let cancelled = false;
    setSkillDetailLoading(true); setSkillDetailError(null);
    void extensionsApi.skillDetail(skillDetails.id).then(detail => {
      if (!cancelled && mounted.current) setSkillDetails(current => current?.id === detail.id ? {...current, ...detail} : current);
    }).catch(error => { if (!cancelled && mounted.current) setSkillDetailError(errorText(error)); })
      .finally(() => { if (!cancelled && mounted.current) setSkillDetailLoading(false); });
    return () => { cancelled = true; };
  }, [skillDetails?.id, native, skillDetailRetry]);
  useEffect(() => {
    if (!authentication?.waiting) return;
    let cancelled = false, request = false;
    const check = async () => {
      if (request) return;
      request = true;
      const sequence = ++epoch.current;
      try {
        const updated = await api.integrationsList();
        if (cancelled || !mounted.current || sequence !== epoch.current) return;
        setItems(updated);
        const item = updated.find(item => item.id === authentication.item.id);
        if (item?.status === "ready") {
          closeAuthentication(); window.dispatchEvent(new Event("hstudio-integrations-changed"));
          onNotify(`${item.name} connected.`);
        } else if (!item || ["error", "needsAuth", "disabled"].includes(item.status)) {
          setAuthentication(current => current ? {...current, waiting: false, authorizationUrl: undefined} : null);
          onNotify(item?.error || "Sign-in did not complete. Try again.", true);
        }
      } catch (error) { if (!cancelled && sequence === epoch.current) { setAuthentication(current => current ? {...current, waiting: false} : null); onNotify(errorText(error), true); } }
      finally { request = false; }
    };
    const timer = window.setInterval(() => void check(), 2000);
    return () => { cancelled = true; window.clearInterval(timer); };
  }, [authentication?.waiting, authentication?.item.id, onNotify]);
  const openAuthorization = async (url: string) => {
    const parsed = new URL(url);
    const loopback = isMcpLoopbackHost(parsed.hostname);
    if ((parsed.protocol !== "https:" && !(parsed.protocol === "http:" && loopback)) || parsed.username || parsed.password)
      throw new Error("The service returned an unsupported authorization URL.");
    await invoke("plugin:opener|open_url", {url: parsed.toString(), with: null});
  };
  const operation = async (key: string, task: () => Promise<void>) => {
    if (pending.current.has(key)) return;
    pending.current.add(key); epoch.current++; setBusy(current => ({...current, [key]: true}));
    try { await task(); }
    catch (error) {
      if (error instanceof IntegrationFieldError) reportFieldError(error.field, error.message);
      else onNotify(errorText(error), true);
    } finally { pending.current.delete(key); if (mounted.current) setBusy(current => ({...current, [key]: false})); }
  };
  const save = () => {
    if (!draft) return;
    let input;
    try { input = integrationInput(draft); } catch (error) {
      if (error instanceof IntegrationFieldError) reportFieldError(error.field, error.message);
      return;
    }
    void operation("editor", async () => {
      const saved = await api.integrationsSave(input); replace(saved);
      // The connection exists now, regardless of its handshake result. Bind the
      // editor immediately so retrying can never create another connection.
      if (mounted.current) setDraft(current => current ? {...current, id: saved.id, catalogId: saved.catalogId || current.catalogId} : null);
      const result = saved.enabled ? await checkSavedIntegration(saved, api.integrationsCheck, api.integrationsList) : {integration: saved};
      const item = result.integration; replace(item);
      if (mounted.current) closeEditor();
      if (needsSignIn(result)) onNotify("Plugin saved. Sign in to finish connecting.");
      else if (saved.enabled && (result.failure || item.status !== "ready")) onNotify(result.failure || item.error || "Plugin saved; connection could not be verified.", true);
      else onNotify("Plugin saved.");
    });
  };
  const install = () => {
    if (!installing || !trustedInstall || transferPending(`install:${installing.id}`)) return;
    const entry = installing, key = `install:${entry.id}`;
    setInstalling(null);
    void operation(key, async () => {
      reportTransfer({id: key, label: entry.name, kind: "plugin", state: "downloading"});
      try {
        const saved = await api.integrationsInstall(entry.id); replace(saved);
        reportTransfer({id: key, label: entry.name, kind: "plugin", state: "checking"});
        const result = await checkSavedIntegration(saved, api.integrationsCheck, api.integrationsList);
        const item = result.integration; replace(item);
        reportTransfer({id: key, label: entry.name, kind: "plugin", state: result.failure && !needsSignIn(result) ? "failed" : "completed", message: needsSignIn(result) ? "Installed. Sign-in required." : result.failure || "Installed"});
        if (needsSignIn(result)) onNotify(`${item.name} installed. Sign in to finish connecting.`);
        else onNotify(result.failure || (item.status === "ready" ? `${item.name} installed and connected.` : item.error || `${item.name} installed; connection could not be verified.`), !!result.failure || item.status !== "ready");
      } catch (error) { reportTransfer({id: key, label: entry.name, kind: "plugin", state: "failed", message: errorText(error)}); throw error; }
    });
  };
  const authenticate = () => {
    if (!authentication) return;
    const current = authentication;
    void operation("authentication", async () => {
      if (current.waiting && current.authorizationUrl) { await openAuthorization(current.authorizationUrl); return; }
      const result = await api.integrationsAuthenticate(current.item.id, current.clientId.trim() || undefined);
      await openAuthorization(result.authorizationUrl);
      if (mounted.current) setAuthentication({...current, authorizationUrl: result.authorizationUrl, waiting: true});
      void refresh();
    });
  };
  const importSkill = () => {
    if (!importingSkill || !trustedSkill || transferPending(`skill-import:${importingSkill}`)) return;
    const path = importingSkill, id = `skill-import:${path}`, label = path.replace(/[\\/]+$/, "").split(/[\\/]/).at(-1) || "Skill";
    setImportingSkill(null); setFilters(current => ({...current, skills: "custom"})); navigate({section: "skills"});
    void operation(id, async () => {
      reportTransfer({id, label, kind: "skill", state: "installing"});
      try { await api.integrationImportSkill(path); await refreshSkills(); window.dispatchEvent(new Event("hstudio-integrations-changed")); reportTransfer({id, label, kind: "skill", state: "completed"}); onNotify("Skill added."); }
      catch (error) { reportTransfer({id, label, kind: "skill", state: "failed", message: errorText(error)}); throw error; }
    });
  };
  const searchMore = () => {
    const next = Object.entries(marketCursors)[0];
    if (!next || searchLoading) return;
    const [sourceId, cursor] = next;
    const request = ++searchEpoch.current;
    setSearchLoading(true); setSearchError(null);
    void marketplaceApi.entries(activeSection, query.trim(), sourceId, cursor).then(result => {
      if (!mounted.current || request !== searchEpoch.current) return;
      setMarketEntries(current => [...new Map([...current, ...result.entries].map(entry => [`${entry.sourceId}:${entry.id}`, entry])).values()]);
      setMarketCursors(current => { const updated = {...current}; if (result.nextCursor) updated[sourceId] = result.nextCursor; else delete updated[sourceId]; return updated; });
    }).catch(error => { if (mounted.current && request === searchEpoch.current) setSearchError(errorText(error)); })
      .finally(() => { if (mounted.current && request === searchEpoch.current) setSearchLoading(false); });
  };
  const sourcesChanged = (source?: MarketplaceSource) => { window.dispatchEvent(new Event("hstudio-marketplaces-changed")); if (mounted.current) { void refreshSources(); if (source && !source.builtin && marketplaceAdding) setFilter("custom"); setMarketRefresh(value => value + 1); } };
  const clearDetailSelection = () => { setLocalSelectedId(undefined); openedSelection.current = undefined; };
  const closePackage = () => { setPackageDetails(null); clearDetailSelection(); };
  const closeConnection = () => { setConnectionDetailsId(null); setConnectionParent(null); clearDetailSelection(); };
  const closeEditor = () => { setDraft(null); setConnectionParent(null); clearDetailSelection(); };
  const closeSkill = () => { setSkillDetails(null); setSkillParent(null); clearDetailSelection(); };
  const openPackageSkill = (skill: InstalledSkill) => {
    setSkillParent(packageDetails);
    setPackageDetails(null);
    setSkillDetails(skill);
  };
  const backToPlugin = () => {
    if (!skillParent) return;
    const current = installedPackages.find(entry => entry.sourceId === skillParent.sourceId && entry.id === skillParent.id);
    const members = [...items.filter(item => skillParent.installedIntegrationIds.includes(item.id)), ...skills.filter(skill => skillParent.installedSkillIds.includes(skill.id))];
    setPackageDetails({...skillParent, ...current, review: skillParent.review, enabled: members.length ? members.every(item => item.enabled !== false) : current?.enabled ?? skillParent.enabled});
    setSkillDetails(null);
    setSkillParent(null);
  };
  const openPackageConnection = (item: McpIntegration) => {
    setConnectionParent(packageDetails);
    setPackageDetails(null);
    if (!connectionCanEdit(item, installedPackages, sources)) setConnectionDetailsId(item.id);
    else setDraft(integrationDraft(item));
  };
  const backFromConnection = () => {
    if (!connectionParent) return;
    const current = installedPackages.find(entry => entry.sourceId === connectionParent.sourceId && entry.id === connectionParent.id);
    const members = [...items.filter(item => connectionParent.installedIntegrationIds.includes(item.id)), ...skills.filter(skill => connectionParent.installedSkillIds.includes(skill.id))];
    setPackageDetails({...connectionParent, ...current, review: connectionParent.review, enabled: members.length ? members.every(item => item.enabled !== false) : current?.enabled ?? connectionParent.enabled});
    setConnectionDetailsId(null); setDraft(null); setConnectionParent(null);
  };
  const authenticateConnection = (item: McpIntegration) => {
    authenticationReturn.current = {id: item.id, parent: connectionParent};
    setConnectionDetailsId(null);
    setDraft(null);
    setAuthentication({item, clientId: "", waiting: false});
  };
  const closeAuthentication = () => {
    setAuthentication(null);
    const target = authenticationReturn.current;
    authenticationReturn.current = null;
    if (target) {
      setConnectionParent(target.parent);
      const item = items.find(item => item.id === target.id);
      if (item && connectionCanEdit(item, installedPackages, sources)) setDraft(integrationDraft(item));
      else setConnectionDetailsId(target.id);
    }
  };
  const configureImage = () => void operation("image-provider", async () => { const value = await api.imageProviderGet(); setImageProvider({...value, apiKey: "", removeKey: false}); });
  const installPackage = () => {
    if (!reviewEntry || !trustedEntry || packageDetailLoading || packageDetailError || inspectedEntries.current.get(`${reviewEntry.sourceId}:${reviewEntry.id}`)?.revision !== reviewEntry.revision || transferPending(`marketplace:${reviewEntry.sourceId}:${reviewEntry.id}`)) return;
    const entry = reviewEntry, id = `marketplace:${entry.sourceId}:${entry.id}`, key = `package-install:${entry.sourceId}:${entry.id}`, kind = entry.kind === "skills" ? "skill" as const : "plugin" as const;
    setReviewEntry(null);
    void operation(key, async () => {
      reportTransfer({id, label: packageName(entry), kind, state: "installing"});
      try {
        await marketplaceApi.install(entry);
        await Promise.all([refresh(), refreshSkills()]); sourcesChanged();
        reportTransfer({id, label: entry.name, kind, state: "completed", message: "Installed"});
        onNotify(`${entry.name} installed.`);
      } catch (error) { reportTransfer({id, label: entry.name, kind, state: "failed", message: errorText(error)}); throw error; }
    });
  };
  const toggleConnection = (item: McpIntegration) => void operation(`enable:${item.id}`, async () => {
    await extensionsApi.setIntegrationEnabled(item.id, !item.enabled);
    const saved = (await api.integrationsList()).find(current => current.id === item.id);
    if (!saved) throw new Error("This plugin is no longer installed.");
    replace(saved);
    if (saved.enabled) { const result = await checkSavedIntegration(saved, api.integrationsCheck, api.integrationsList); replace(result.integration); if (result.failure && !needsSignIn(result)) onNotify(result.failure, true); }
  });
  const toggleSkill = (skill: InstalledSkill) => void operation(`enable:${skill.id}`, async () => {
    const enabled = skill.enabled === false;
    await extensionsApi.setSkillEnabled(skill.id, enabled); await refreshSkills();
    if (mounted.current) setSkillDetails(current => current?.id === skill.id ? {...current, enabled} : current);
    window.dispatchEvent(new Event("hstudio-integrations-changed"));
  });
  const togglePackage = (entry: MarketplaceEntry) => void operation(`enable-package:${entry.sourceId}:${entry.id}`, async () => {
    const enabled = entry.enabled === false;
    await marketplaceApi.setEnabled(entry, enabled); await Promise.all([refresh(), refreshSkills()]);
    if (mounted.current) { setPackageDetails(current => current?.id === entry.id && current.sourceId === entry.sourceId ? {...current, enabled} : current); setMarketEntries(current => current.map(item => item.id === entry.id && item.sourceId === entry.sourceId ? {...item, enabled} : item)); }
    window.dispatchEvent(new Event("hstudio-integrations-changed"));
  });
  const startCatalogSetup = (entry: IntegrationCatalogEntry) => { setCatalogDetails(null); if (entry.installable) { setInstalling(entry); setTrustedInstall(false); } else setDraft(integrationDraft(entry)); };
  const startPackageReview = (entry: MarketplaceEntry) => { setPackageDetails(null); setReviewEntry(entry); setTrustedEntry(false); };
  const copy = (text: string) => { void copyText(text).then(() => onNotify("Copied")).catch(error => onNotify(errorText(error), true)); };
  const uninstallPackage = () => {
    if (!uninstallingPackage) return;
    const entry = uninstallingPackage;
    void operation(`uninstall:${entry.sourceId}:${entry.id}`, async () => {
      const result = await extensionsApi.uninstallPackage(entry);
      inspectedEntries.current.delete(`${entry.sourceId}:${entry.id}`);
      await Promise.all([refresh(), refreshSkills()]);
      if (mounted.current) { setUninstallingPackage(null); setMarketEntries(current => current.map(item => item.sourceId === entry.sourceId && item.id === entry.id ? {...item, installed: false, enabled: null, installedIntegrationIds: [], installedSkillIds: []} : item)); }
      sourcesChanged(); onNotify(result.preservedSkillIds?.length ? "Extension uninstalled. Shared or modified skills were kept." : "Extension uninstalled.");
    });
  };
  const filter = query.trim().toLowerCase();
  const originForPackage = (entry: MarketplaceEntry): ExtensionOrigin => sources.find(source => source.id === entry.sourceId)?.builtin ? "public" : "custom";
  const originForConnection = (item: McpIntegration): ExtensionOrigin => {
    const linked = packageForInstalledId(installedPackages, item.id);
    return linked ? originForPackage(linked) : catalog.some(entry => entry.id === item.catalogId) ? "public" : "custom";
  };
  const originForSkill = (skill: InstalledSkill): ExtensionOrigin => {
    if (skill.builtin || skill.id.startsWith("builtin:")) return "system";
    const linked = packageForInstalledId(installedPackages, skill.id);
    return linked ? originForPackage(linked) : "custom";
  };
  const allowed = (origin: ExtensionOrigin) => isSearching || matchesExtensionFilter(activeFilter, origin);
  const packageMatches = (entry: MarketplaceEntry) => `${packageName(entry)} ${entry.name} ${entry.shortDescription || ""} ${entry.description}`.toLowerCase().includes(filter);
  const shownConnections = items.filter(item => `${item.name} ${item.description}`.toLowerCase().includes(filter));
  const shownSkills = skills.filter(item => `${skillName(item)} ${item.shortDescription || ""} ${item.name} ${item.description}`.toLowerCase().includes(filter));
  const currentSourceIds = new Set(sources.filter(sourceMatches).map(source => source.id));
  const combinedEntries = [...new Map([...marketEntries.filter(entry => currentSourceIds.has(entry.sourceId)), ...installedPackages.filter(entry => entry.kind === activeSection)].map(entry => [`${entry.sourceId}:${entry.id}`, entry])).values()];
  const visibleEntries = combinedEntries.filter(entry => packageMatches(entry) && allowed(originForPackage(entry))).map(entry => {
    const linked = items.filter(item => item.catalogId?.startsWith(`marketplace:${entry.sourceId}:${entry.id}:`));
    const integrationIds = [...new Set([...(entry.installedIntegrationIds || []), ...linked.map(item => item.id)])];
    const members = [...integrationIds.map(id => items.find(item => item.id === id)), ...(entry.installedSkillIds || []).map(id => skills.find(skill => skill.id === id))].filter((item): item is McpIntegration | InstalledSkill => !!item);
    return {...entry, installedIntegrationIds: integrationIds, installed: entry.installed || !!members.length, enabled: members.length ? members.every(item => item.enabled !== false) : entry.enabled};
  });
  const claimedConnections = new Set(visibleEntries.flatMap(entry => entry.installedIntegrationIds || []));
  const claimedSkills = new Set(visibleEntries.flatMap(entry => entry.installedSkillIds || []));
  const looseConnections = shownConnections.filter(item => !claimedConnections.has(item.id) && allowed(originForConnection(item)));
  const looseSkills = shownSkills.filter(skill => !claimedSkills.has(skill.id) && allowed(originForSkill(skill)));
  const sidebarConnectionIds = new Set(installedPackages.flatMap(entry => entry.installedIntegrationIds));
  const sidebarSkillIds = new Set(installedPackages.flatMap(entry => entry.installedSkillIds));
  const quickConnections = items.filter(item => !sidebarConnectionIds.has(item.id));
  const quickSkills = skills.filter(skill => !skill.builtin && !skill.id.startsWith("builtin:") && !sidebarSkillIds.has(skill.id));
  const curatedEntries = activeSection === "plugins" && allowed("public") ? catalog.filter(entry => !items.some(item => item.catalogId === entry.id || item.name === entry.name) && !visibleEntries.some(item => item.name.toLowerCase() === entry.name.toLowerCase()) && `${entry.name} ${entry.description}`.toLowerCase().includes(filter)) : [];
  const installedEntries = visibleEntries.filter(entry => entry.installed);
  const availableEntries = visibleEntries.filter(entry => !entry.installed);
  const installedCount = installedEntries.length + (activeSection === "plugins" ? looseConnections.length : looseSkills.length);
  const availableCount = availableEntries.length + curatedEntries.length;
  const hasResults = installedCount + availableCount;
  const connectionDetails = items.find(item => item.id === connectionDetailsId);
  const connectionProbes = useIntegrationProbes({
    enabled: native && !authentication && !Object.values(busy).some(Boolean), items,
    ids: [...(connectionDetailsId ? [connectionDetailsId] : []), ...(packageDetails?.installedIntegrationIds || []), ...(draft?.id ? [draft.id] : [])],
    probe: probePluginConnection, onUpdate: replace,
  });
  const menuBusy = (id: string) => !!busy[`enable:${id}`] || !!busy[id] || !!busy.delete || !!busy["remove-skill"];
  const entryBusy = (entry: MarketplaceEntry) => !!busy[`enable-package:${entry.sourceId}:${entry.id}`] || !!busy[`uninstall:${entry.sourceId}:${entry.id}`];
  const connectionCard = (item: McpIntegration) => <ExtensionCard key={item.id} name={item.name} description={item.description || "MCP server connection"} icon={marketplaceIcon(item.icon) ? <img src={marketplaceIcon(item.icon)} alt=""/> : <Icon name={item.transport === "stdio" ? "terminal" : "globe"}/>} installed enabled={item.enabled} busy={menuBusy(item.id)} onOpen={() => navigate({section: "plugins", selectedId: item.id})} onToggle={() => toggleConnection(item)} onUninstall={() => setDeleting(item)}/>;
  const skillCard = (skill: InstalledSkill) => <ExtensionCard key={skill.id} name={skillName(skill)} description={skill.shortDescription || skill.description} icon={marketplaceIcon(skill.icon) ? <img src={marketplaceIcon(skill.icon)} alt=""/> : <Icon name={skillIcon(skill)}/>} installed enabled={skill.enabled !== false} busy={menuBusy(skill.id)} onOpen={() => navigate({section: "skills", selectedId: skill.id})} onToggle={() => toggleSkill(skill)} onUninstall={skill.removable ? () => setRemovingSkill(skill) : undefined} uninstallReason={!skill.removable ? "Included with hStudio; disable it to stop using it" : undefined}/>;
  const packageCard = (entry: MarketplaceEntry) => <ExtensionCard key={`${entry.sourceId}:${entry.id}`} name={packageName(entry)} description={entry.shortDescription || entry.description} icon={marketplaceIcon(entry.icon) ? <img src={marketplaceIcon(entry.icon)} alt=""/> : <Icon name={activeSection === "skills" ? "file" : "plug"}/>} installed={entry.installed} enabled={entry.enabled !== false} supported={entry.compatible} busy={entryBusy(entry)} pending={!!busy[`package-install:${entry.sourceId}:${entry.id}`] || transferPending(`marketplace:${entry.sourceId}:${entry.id}`)} onOpen={() => setPackageDetails(entry)} onInstall={native && entry.compatible ? () => startPackageReview(entry) : undefined} onToggle={() => togglePackage(entry)} onUninstall={() => setUninstallingPackage(entry)}/>;
  const curatedCard = (entry: IntegrationCatalogEntry) => <ExtensionCard key={entry.id} name={entry.name} description={entry.description} icon={marketplaceIcon(entry.icon) ? <img src={marketplaceIcon(entry.icon)} alt=""/> : <Icon name="plug"/>} supported={entry.supported !== false && !entry.manualSetup} pending={!!busy[`install:${entry.id}`] || transferPending(`install:${entry.id}`)} onOpen={() => setCatalogDetails(entry)} onInstall={native && entry.supported !== false && !entry.manualSetup ? () => startCatalogSetup(entry) : undefined}/>;
  const installedCards = <>{activeSection === "plugins" ? looseConnections.map(connectionCard) : looseSkills.map(skillCard)}{installedEntries.map(packageCard)}</>;
  const availableCards = <>{availableEntries.map(packageCard)}{curatedEntries.map(curatedCard)}</>;
  return <>
    <div className={`plugins-workspace workspace${sidebarOpen ? "" : " sidebar-collapsed"}`}>
      <aside className={`plugins-sidebar workspace-sidebar${sidebarOpen ? "" : " is-collapsed"}`} aria-hidden={!sidebarOpen} inert={!sidebarOpen} aria-label="Extensions"><h2 className="plugins-workspace-title">Extensions</h2>
        <nav className="plugins-primary-navigation" aria-label="Browse capabilities">
          <button className={activeSection === "plugins" && !activeSelectedId ? "selected" : ""} onClick={() => { navigate({section: "plugins"}); setQuery(""); }}><Icon name="plug"/>Plugins</button>
          <button className={activeSection === "skills" && !activeSelectedId ? "selected" : ""} onClick={() => { navigate({section: "skills"}); setQuery(""); }}><Icon name="file"/>Skills</button>
        </nav>
        <div className="plugins-sidebar-heading">Installed</div>
        <nav className="plugins-installed-navigation" aria-label="Installed plugins and skills">
          {installedPackages.map(entry => <button key={installedPackageKey(entry)} className={activeSelectedId === installedPackageKey(entry) ? "selected" : ""} onClick={() => navigate({section: entry.kind === "skills" ? "skills" : "plugins", selectedId: installedPackageKey(entry)})}>{marketplaceIcon(entry.icon) ? <img className="workspace-item-icon" src={marketplaceIcon(entry.icon)} alt=""/> : <Icon name={entry.kind === "skills" ? "file" : "plug"}/>}<span>{packageName(entry)}</span></button>)}
          {quickConnections.map(item => <button key={item.id} className={activeSelectedId === item.id ? "selected" : ""} onClick={() => navigate({section: "plugins", selectedId: item.id})}>{marketplaceIcon(item.icon) ? <img className="workspace-item-icon" src={marketplaceIcon(item.icon)} alt=""/> : <Icon name="plug"/>}<span>{item.name}</span>{item.status === "connecting" && <Spinner/>}</button>)}
          {quickSkills.map(skill => <button key={skill.id} className={activeSelectedId === skill.id ? "selected" : ""} onClick={() => navigate({section: "skills", selectedId: skill.id})}>{marketplaceIcon(skill.icon) ? <img className="workspace-item-icon" src={marketplaceIcon(skill.icon)} alt=""/> : <Icon name={skillIcon(skill)}/>}<span>{skillName(skill)}</span></button>)}
          {!installedPackages.length && !quickConnections.length && !quickSkills.length && !loading && !skillsLoading && <p>No plugins or skills installed.</p>}
        </nav>
      </aside>
      <div className="plugins-main plugins-browser workspace-scroll" data-workspace-scroll="plugins">
        <CatalogHeader title={activeSection === "plugins" ? "Plugins" : "Skills"} subtitle={activeSection === "plugins" ? "Seamlessly connect hChat to tools using plugins" : "Specialise hChat with skills"} query={query} onQueryChange={setQuery} searchLabel={`Search ${activeSection}`} onSettings={() => setCatalogSettingsOpen(true)} settingsLabel={`${activeSection === "plugins" ? "Plugin" : "Skill"} settings`}>
          <Select id="plugin-add" aria-label="Add plugin, skill or marketplace" value="" fitContent className="plugins-add-select" optionIcons={{"": "plus", create: activeSection === "skills" ? "compose" : "blocks", mcp: "plug", skill: "file", marketplace: "globe"}} disabled={!native}
            onChange={event => { if (event.target.value === "create") onCreate?.(activeSection === "skills" ? "skill" : "plugin"); else if (event.target.value === "mcp") { setConnectionParent(null); setDraft(integrationDraft()); setFilters(current => ({...current, plugins: "custom"})); navigate({section: "plugins"}); } else if (event.target.value === "skill") void operation("choose-skill", async () => { const path = await api.chooseAgentDirectory(); if (path && mounted.current) { setImportingSkill(path); setTrustedSkill(false); } }); else if (event.target.value === "marketplace") { setMarketplaceOpen(true); setMarketplaceAdding(true); } }}>
            <option value="" disabled hidden>Add</option>{onCreate && <option value="create">{activeSection === "skills" ? "Create Skill" : "Create Plugin"}</option>}<option value="mcp">Custom MCP server</option><option value="skill">Import skill</option><option value="marketplace">Add marketplace</option>
          </Select>
        </CatalogHeader>
        {!isSearching && <div className="plugins-source-row"><div className="workspace-tabs" role="tablist" aria-label="Catalog filters">{extensionFilters(activeSection).map(value => <button key={value} role="tab" aria-selected={activeFilter === value} onClick={() => setFilter(value)}>{{all: "All", public: "Public", system: "System", custom: "Custom"}[value]}</button>)}</div></div>}
        {(loading || (activeSection === "skills" && skillsLoading)) && <div className="integration-loading"><Spinner/>Loading {activeSection}…</div>}
        {searchLoading && !visibleEntries.length && <div className="plugins-catalog-status" role="status"><Spinner/>Searching marketplaces…</div>}
        {activeSection === "plugins" && sources.some(source => source.id === "mcp-registry" && source.enabled) && !!query.trim() && !canSearchIntegrationRegistry(query) && <div className="plugins-catalog-status" role="status">Type at least 3 characters to search the MCP Registry.</div>}
        {(loadError || searchError || (activeSection === "skills" && skillsError)) && <div className="integration-search-error" role="status"><span>{loadError || searchError || skillsError}</span><Button small icon="refresh" onClick={() => { void refresh(); void refreshSkills(); void refreshSources(); setSearchRetry(value => value + 1); }}>Try again</Button></div>}
        <>
          {!!installedCount && <section className="extension-catalog-section"><h2>Installed</h2><div className="plugins-catalog-grid">{installedCards}</div></section>}
          {!!availableCount && <section className="extension-catalog-section"><h2>Available {activeSection}</h2><div className="plugins-catalog-grid">{availableCards}</div></section>}
        </>
        {!loading && !searchLoading && !hasResults && (!query.trim() || canSearchIntegrationRegistry(query)) && <Empty icon="search" title={isSearching ? "No matching results" : activeFilter === "custom" ? `No custom ${activeSection}` : `No ${activeSection} available`}/>}
        {!!Object.keys(marketCursors).length && <div className="integration-catalog-more"><Button small busy={searchLoading} onClick={searchMore}>View more</Button></div>}
        {appVersion && <footer className="page-version" aria-label="App version">hStudio {appVersion}</footer>}
      </div>
    </div>
    {catalogSettingsOpen && <CatalogSettings kind={activeSection} native={native} onNotify={onNotify} onClose={() => setCatalogSettingsOpen(false)} onSourcesChanged={sourcesChanged}/>}
    {marketplaceOpen && <MarketplaceManager kind={activeSection} native={native} onNotify={onNotify} onClose={() => setMarketplaceOpen(false)} onSourcesChanged={sourcesChanged} initialAdd={marketplaceAdding}/>}
    {reviewEntry && <Modal title={reviewEntry.compatible ? `Install ${packageName(reviewEntry)}` : packageName(reviewEntry)} className="plugin-review-dialog" onClose={() => { if (!busy[`package-install:${reviewEntry.sourceId}:${reviewEntry.id}`]) setReviewEntry(null); }}
      footer={<><Button disabled={!!busy[`package-install:${reviewEntry.sourceId}:${reviewEntry.id}`]} onClick={() => setReviewEntry(null)}>Cancel</Button>{reviewEntry.compatible && <Button variant="primary" icon="download" busy={!!busy[`package-install:${reviewEntry.sourceId}:${reviewEntry.id}`]} disabled={!trustedEntry || packageDetailLoading || !!packageDetailError || inspectedEntries.current.get(`${reviewEntry.sourceId}:${reviewEntry.id}`)?.revision !== reviewEntry.revision} disabledReason="Review and approve this package before installing it." onClick={installPackage}>Install {reviewEntry.kind === "skills" ? "skill" : "plugin"}</Button>}</>}>
      <p className="guard-description">{reviewEntry.shortDescription || reviewEntry.description}</p>
      {packageDetailLoading && <p className="plugins-catalog-status" role="status"><Spinner/>Reading package…</p>}
      {packageDetailError && <div className="integration-search-error"><span>{packageDetailError}</span><Button small icon="refresh" onClick={() => { inspectedEntries.current.delete(`${reviewEntry.sourceId}:${reviewEntry.id}`); setPackageDetailRetry(value => value + 1); }}>Try again</Button></div>}
      {!!packageContent(reviewEntry) && <div className="extension-content"><ChatMarkdown text={packageContent(reviewEntry)} onCopy={copy}/></div>}
      <dl className="plugin-review-metadata"><div><dt>Marketplace</dt><dd>{sources.find(source => source.id === reviewEntry.sourceId)?.name || reviewEntry.sourceId}</dd></div>{reviewEntry.version && <div><dt>Version</dt><dd>{reviewEntry.version}</dd></div>}<div><dt>Revision</dt><dd><code>{reviewEntry.revision.slice(0, 12)}</code></dd></div></dl>
      {reviewEntry.setupNotes && <p className="form-help">{reviewEntry.setupNotes}</p>}
      {openLink(reviewEntry.website) && <a className="plugin-documentation-link" href={openLink(reviewEntry.website)} target="_blank" rel="noopener noreferrer">Documentation<Icon name="external"/></a>}
      {!!Object.keys(packageRecipe(reviewEntry)).length && <Disclosure summary="Package contents" className="plugin-package-review"><pre>{JSON.stringify(packageRecipe(reviewEntry), null, 2)}</pre></Disclosure>}
      {reviewEntry.compatible && <label className="integration-trust"><input type="checkbox" checked={trustedEntry} disabled={packageDetailLoading || !!packageDetailError || !!busy[`package-install:${reviewEntry.sourceId}:${reviewEntry.id}`]} onChange={event => setTrustedEntry(event.target.checked)}/><span>I reviewed this package and trust its tools and instructions.</span></label>}
    </Modal>}
    {catalogDetails && <Modal title={catalogDetails.name} className="plugin-details-dialog" onClose={() => setCatalogDetails(null)} footer={<><Button onClick={() => setCatalogDetails(null)}>Done</Button>{catalogDetails.supported !== false && !catalogDetails.manualSetup && <Button variant="primary" icon="plus" disabled={!native || transferPending(`install:${catalogDetails.id}`)} onClick={() => startCatalogSetup(catalogDetails)}>{catalogDetails.installable ? "Install plugin" : "Set up connection"}</Button>}</>}>
      <ExtensionIdentity icon={marketplaceIcon(catalogDetails.icon) ? <img src={marketplaceIcon(catalogDetails.icon)} alt=""/> : <Icon name="plug"/>} description={catalogDetails.description}/>
      {catalogDetails.setupNotes && <p className="form-help">{catalogDetails.setupNotes}</p>}
      {openLink(catalogDetails.website) && <a className="plugin-documentation-link" href={openLink(catalogDetails.website)} target="_blank" rel="noopener noreferrer">Documentation<Icon name="external"/></a>}
    </Modal>}
    {connectionDetails && <Modal title={connectionDetails.name} className="plugin-details-dialog" onClose={closeConnection} onBack={connectionParent ? backFromConnection : undefined} backLabel={connectionParent ? `Back to ${packageName(connectionParent)}` : undefined} headerActions={!connectionParent ? <Switch label={`Enable ${connectionDetails.name}`} checked={connectionDetails.enabled} disabled={!!busy[`enable:${connectionDetails.id}`]} onChange={() => toggleConnection(connectionDetails)}/> : undefined} footer={<>{!connectionParent && <Button variant="danger integration-remove-control" small icon="trash" onClick={() => { closeConnection(); setDeleting(connectionDetails); }}>Uninstall plugin</Button>}<Button onClick={closeConnection}>Done</Button></>}>
      <ExtensionIdentity icon={marketplaceIcon(connectionDetails.icon || connectionParent?.icon) ? <img src={marketplaceIcon(connectionDetails.icon || connectionParent?.icon)} alt=""/> : <Icon name={connectionDetails.transport === "stdio" ? "terminal" : "globe"}/>} description={connectionDetails.description}/>
      <PluginConnection item={connectionDetails} title="Connection" checking={connectionProbes[connectionDetails.id]} busy={!!busy[`enable:${connectionDetails.id}`]}
        onEnable={() => toggleConnection(connectionDetails)} onAuthenticate={() => authenticateConnection(connectionDetails)}
        />
    </Modal>}
    {packageDetails && <Modal title={packageName(packageDetails)} className="plugin-details-dialog" onClose={closePackage}
      headerActions={packageDetails.installed ? <Switch label={`Enable ${packageName(packageDetails)}`} checked={packageDetails.enabled !== false} disabled={packageDetailLoading || !!busy[`enable-package:${packageDetails.sourceId}:${packageDetails.id}`]} onChange={() => togglePackage(packageDetails)}/> : undefined}
      footer={<>{packageDetails.installed && <Button variant="danger integration-remove-control" small icon="trash" onClick={() => { closePackage(); setUninstallingPackage(packageDetails); }}>Uninstall</Button>}<Button onClick={closePackage}>Done</Button>{!packageDetails.installed && packageDetails.compatible && <Button variant="primary" icon="plus" disabled={!native || transferPending(`marketplace:${packageDetails.sourceId}:${packageDetails.id}`)} onClick={() => { closePackage(); startPackageReview(packageDetails); }}>Install {packageDetails.kind === "skills" ? "skill" : "plugin"}</Button>}</>}>
      <ExtensionIdentity icon={marketplaceIcon(packageDetails.icon) ? <img src={marketplaceIcon(packageDetails.icon)} alt=""/> : <Icon name={packageDetails.kind === "skills" ? "file" : "plug"}/>} description={packageDetails.shortDescription || packageDetails.description}/>
      {packageDetailLoading && <p className="plugins-catalog-status" role="status"><Spinner/>Reading package…</p>}
      {packageDetailError && <div className="integration-search-error"><span>{packageDetailError}</span><Button small icon="refresh" onClick={() => { inspectedEntries.current.delete(`${packageDetails.sourceId}:${packageDetails.id}`); setPackageDetailRetry(value => value + 1); }}>Try again</Button></div>}
      {(!!packageDetails.installedIntegrationIds?.length || !!reviewRecords(packageDetails.review.bundledConnections).length) && <section className="extension-detail-section"><h3>Connections</h3>
        {(packageDetails.installedIntegrationIds || []).map(id => items.find(item => item.id === id)).filter((item): item is McpIntegration => !!item).map(item => <PluginConnectionCard key={item.id} item={item} checking={connectionProbes[item.id]} busy={!!busy[`enable:${item.id}`] || !!busy[`enable-package:${packageDetails.sourceId}:${packageDetails.id}`]} onOpen={() => openPackageConnection(item)}/>) }
        {!packageDetails.installed && reviewRecords(packageDetails.review.bundledConnections).map((connection, index) => <div className="plugin-connection-card" key={index}><header><h4>{recordText(connection, "name")}</h4></header><div className="plugin-connection-state"><Icon name="plug"/><span>{recordText(connection, "transport") === "stdio" ? "Local MCP tools" : recordText(connection, "transport") === "http" ? "Remote MCP tools" : "MCP tools"}</span></div></div>)}
      </section>}
      {!!reviewRecords(packageDetails.review.registeredApps).length && <section className="extension-detail-section"><h3>Apps</h3>{reviewRecords(packageDetails.review.registeredApps).map((app, index) => <div className="extension-included-item" key={index}><Icon name="plug"/><div><h4>{recordText(app, "name") || recordText(app, "id")}</h4>{recordText(app, "reason") && <p>{recordText(app, "reason")}</p>}{openLink(recordText(app, "documentationUrl")) && <a className="plugin-documentation-link" href={openLink(recordText(app, "documentationUrl"))} target="_blank" rel="noopener noreferrer">Documentation<Icon name="external"/></a>}</div></div>)}</section>}
      {!(packageDetails.kind === "skills" && (packageDetails.installedSkillIds || []).length <= 1 && !!packageContent(packageDetails)) && (!!packageDetails.installedSkillIds?.length || !!reviewRecords(packageDetails.review.bundledSkills).length) && <section className="extension-detail-section"><h3>Skills</h3>
        {(packageDetails.installedSkillIds || []).map(id => skills.find(skill => skill.id === id)).filter((item): item is InstalledSkill => !!item).map(skill => <button className="extension-included-item extension-included-button" key={skill.id} onClick={() => openPackageSkill(skill)}>{marketplaceIcon(skill.icon) ? <img src={marketplaceIcon(skill.icon)} alt=""/> : <Icon name={skillIcon(skill)}/>}<div><h4>{skillName(skill)}</h4><p>{skill.shortDescription || skill.description}</p></div><Icon name="chevron"/></button>)}
        {!packageDetails.installed && reviewRecords(packageDetails.review.bundledSkills).map((skill, index) => <div className="extension-included-item" key={index}>{marketplaceIcon(recordText(skill, "icon")) ? <img src={marketplaceIcon(recordText(skill, "icon"))} alt=""/> : <Icon name="file"/>}<div><h4>{recordText(skill, "displayName") || recordText(skill, "name")}</h4><p>{recordText(skill, "description")}</p></div></div>)}
      </section>}
      {packageDetails.setupNotes && !(packageDetails.installed && packageDetails.kind === "skills") && <p className="form-help">{packageDetails.setupNotes}</p>}
      <dl className="plugin-review-metadata"><div><dt>Marketplace</dt><dd>{sources.find(source => source.id === packageDetails.sourceId)?.name || packageDetails.sourceId}</dd></div>{packageDetails.version && <div><dt>Version</dt><dd>{packageDetails.version}</dd></div>}{packageDetails.kind === "skills" && packageDetails.installedSkillIds?.length === 1 && skills.some(skill => skill.id === packageDetails.installedSkillIds[0]) && <div><dt>When loaded</dt><dd>≈{number(skills.find(skill => skill.id === packageDetails.installedSkillIds[0])?.estimatedLoadTokens || 0)} tokens</dd></div>}</dl>
      {openLink(packageDetails.website) && <a className="plugin-documentation-link" href={openLink(packageDetails.website)} target="_blank" rel="noopener noreferrer">Documentation<Icon name="external"/></a>}
      {!!packageContent(packageDetails) && <div className={packageDetails.kind === "skills" ? "extension-content extension-skill-source" : "extension-content"} tabIndex={packageDetails.kind === "skills" ? 0 : undefined} role={packageDetails.kind === "skills" ? "region" : undefined} aria-label={packageDetails.kind === "skills" ? "Skill instructions" : undefined}><ChatMarkdown text={packageContent(packageDetails)} onCopy={copy}/></div>}
    </Modal>}
    {skillDetails && <Modal title={skillName(skillDetails)} className="plugin-details-dialog" onClose={closeSkill}
      onBack={skillParent ? backToPlugin : undefined} backLabel={skillParent ? `Back to ${packageName(skillParent)}` : undefined}
      headerActions={<Switch label={`Enable ${skillName(skillDetails)}`} checked={skillDetails.enabled !== false} disabled={!!busy[`enable:${skillDetails.id}`] || skillDetailLoading} onChange={() => toggleSkill(skillDetails)}/>}
      footer={<>{skillDetails.removable && <Button variant="danger" icon="trash" onClick={() => { setRemovingSkill(skillDetails); closeSkill(); }}>Uninstall</Button>}<Button onClick={closeSkill}>Done</Button></>}>
      <ExtensionIdentity icon={marketplaceIcon(skillDetails.icon) ? <img src={marketplaceIcon(skillDetails.icon)} alt=""/> : <Icon name={skillIcon(skillDetails)}/>} description={skillDetails.shortDescription || skillDetails.description}/>
      <dl className="plugin-review-metadata"><div><dt>Source</dt><dd>{skillDetails.id.startsWith("builtin:") ? "Included with hStudio" : skillDetails.source}</dd></div><div><dt>When loaded</dt><dd>≈{number(skillDetails.estimatedLoadTokens)} tokens</dd></div></dl>
      {skillDetails.requirement && <p className="form-help">{skillDetails.requirement}</p>}
      {(skillDetails.id.endsWith(":image-generation") || skillDetails.name === "image-generation") && <Button icon="settings" busy={!!busy["image-provider"]} onClick={() => { closeSkill(); configureImage(); }}>Configure image provider</Button>}
      {skillDetailLoading ? <p className="plugins-catalog-status" role="status"><Spinner/>Reading skill…</p> : skillDetailError ? <div className="integration-search-error"><span>{skillDetailError}</span><Button small icon="refresh" onClick={() => setSkillDetailRetry(value => value + 1)}>Try again</Button></div> : skillDetails.content && <div className="extension-content extension-skill-source" tabIndex={0} role="region" aria-label="Skill instructions"><ChatMarkdown text={skillDetails.content} onCopy={copy}/></div>}
    </Modal>}
    {imageProvider && <Modal title="Image generation" className="integration-editor" onClose={() => { if (!busy["image-save"]) setImageProvider(null); }} footer={<><Button disabled={!!busy["image-save"]} onClick={() => setImageProvider(null)}>Cancel</Button><Button variant="primary" busy={!!busy["image-save"]} validate
      onClick={() => void operation("image-save", async () => { await api.imageProviderSave({baseUrl: imageProvider.baseUrl.trim(), modelId: imageProvider.modelId.trim(), ...(imageProvider.apiKey ? {apiKey: imageProvider.apiKey} : imageProvider.removeKey ? {apiKey: ""} : {})}); await refreshSkills(); setImageProvider(null); window.dispatchEvent(new Event("hstudio-integrations-changed")); onNotify("Image provider saved."); })}>Save provider</Button></>}>
      <fieldset className="integration-editor-fields" disabled={!!busy["image-save"]}>
        <Field label="Base URL" help="An image generation service with an OpenAI-compatible API."><input id="image-provider-url" className="text-input" type="url" required value={imageProvider.baseUrl} onChange={event => setImageProvider({...imageProvider, baseUrl: event.target.value})} placeholder="https://example.com/v1"/></Field>
        <Field label="Model ID"><input id="image-provider-model" className="text-input" required value={imageProvider.modelId} onChange={event => setImageProvider({...imageProvider, modelId: event.target.value})}/></Field>
        <Field label="API key" help={imageProvider.hasApiKey ? "A key is saved. Leave blank to keep it for the same provider." : "Optional if the provider does not require authentication."}><input id="image-provider-key" className="text-input" type="password" autoComplete="new-password" value={imageProvider.apiKey} placeholder={imageProvider.hasApiKey ? "Saved key" : "Optional"} onChange={event => setImageProvider({...imageProvider, apiKey: event.target.value, removeKey: false})}/></Field>
        {imageProvider.hasApiKey && !imageProvider.apiKey && <label className="integration-trust"><input type="checkbox" checked={imageProvider.removeKey} onChange={event => setImageProvider({...imageProvider, removeKey: event.target.checked})}/><span>Remove saved key</span></label>}
      </fieldset>
    </Modal>}
    {draft && <IntegrationEditor draft={draft} onBack={connectionParent ? backFromConnection : undefined} backLabel={connectionParent ? `Back to ${packageName(connectionParent)}` : undefined} setDraft={setDraft} busy={!!busy.editor || !!busy["choose-icon"] || !!(draft.id && busy[draft.id])} onSave={save} onClose={closeEditor}
      connection={items.find(item => item.id === draft.id)} checking={draft.id ? connectionProbes[draft.id] : false}
      onAuthenticate={() => { const item = items.find(item => item.id === draft.id); if (item) authenticateConnection(item); }}
      onChooseIcon={() => void operation("choose-icon", async () => { const icon = await api.integrationChooseIcon(); if (icon && mounted.current) setDraft(current => current ? {...current, icon} : null); })}
      onDelete={draft.id ? () => { const item = items.find(item => item.id === draft.id); if (item) { closeEditor(); setDeleting(item); } } : undefined}/>}
    {installing && <Modal title={`Install ${installing.name}`} className="integration-install-dialog" onClose={() => { if (!busy[`install:${installing.id}`]) setInstalling(null); }}
      footer={<><Button disabled={!!busy[`install:${installing.id}`]} onClick={() => setInstalling(null)}>Cancel</Button><Button variant="primary" icon="download"
        busy={!!busy[`install:${installing.id}`]} disabled={!trustedInstall} disabledReason="Approve installation before continuing." onClick={install}>Install and connect</Button></>}>
      <p className="guard-description">{installing.description}</p>
      <p className="form-help">hStudio downloads this integration and its runtime into its own data folder, then checks the connection.</p>
      {installing.setupNotes && <p className="form-help integration-setup-notes">{installing.setupNotes}</p>}
      <label id="integration-install-trust" className="integration-trust"><input type="checkbox" checked={trustedInstall} disabled={!!busy[`install:${installing.id}`]}
        onChange={event => setTrustedInstall(event.target.checked)}/><span>I trust {installing.name} and allow it to run on this computer.</span></label>
      {busy[`install:${installing.id}`] && <p className="form-help integration-install-progress" role="status"><Spinner/>Installing and connecting…</p>}
    </Modal>}
    {importingSkill && <Modal title="Import skill" className="integration-import-dialog" onClose={() => { if (!busy[`skill-import:${importingSkill}`]) setImportingSkill(null); }}
      footer={<><Button disabled={!!busy[`skill-import:${importingSkill}`]} onClick={() => setImportingSkill(null)}>Cancel</Button><Button variant="primary" icon="plus"
        busy={!!busy[`skill-import:${importingSkill}`]} disabled={!trustedSkill} disabledReason="Review and approve the skill before importing."
        onClick={importSkill}>Import skill</Button></>}>
      <p className="guard-description">Import the instructions and supporting files from this folder into hStudio. Scripts remain inactive during import.</p>
      <code className="integration-import-path">{importingSkill}</code>
      <label className="integration-trust"><input type="checkbox" checked={trustedSkill} disabled={!!busy[`skill-import:${importingSkill}`]}
        onChange={event => setTrustedSkill(event.target.checked)}/><span>I trust this skill's instructions and files.</span></label>
    </Modal>}
    {uninstallingPackage && <Modal title={`Uninstall ${packageName(uninstallingPackage)}?`} onClose={() => { if (!entryBusy(uninstallingPackage)) setUninstallingPackage(null); }} footer={<><Button disabled={entryBusy(uninstallingPackage)} onClick={() => setUninstallingPackage(null)}>Cancel</Button><Button variant="danger" icon="trash" busy={entryBusy(uninstallingPackage)} onClick={uninstallPackage}>Uninstall</Button></>}>
      <p className="guard-description">Remove this extension's connections and owned skills from hStudio. Your models, chats and original source files are kept.</p>
    </Modal>}
    {removingSkill && <Modal title={`Uninstall ${skillName(removingSkill)}?`} onClose={() => { if (!busy["remove-skill"]) setRemovingSkill(null); }}
      footer={<><Button disabled={!!busy["remove-skill"]} onClick={() => setRemovingSkill(null)}>Cancel</Button><Button variant="danger" icon="trash" busy={!!busy["remove-skill"]}
        onClick={() => void operation("remove-skill", async () => { await api.integrationDeleteSkill(removingSkill.id); await refreshSkills(); if (mounted.current) setRemovingSkill(null); window.dispatchEvent(new Event("hstudio-integrations-changed")); onNotify("Skill removed."); })}>Uninstall skill</Button></>}>
      <p className="guard-description">Remove this imported skill from hStudio. The original folder is kept.</p>
    </Modal>}
    {authentication && <Modal title={`Connect ${authentication.item.name}`} className="integration-auth-dialog"
      onClose={() => { if (!busy.authentication) closeAuthentication(); }} onBack={authenticationReturn.current ? closeAuthentication : undefined} backLabel={`Back to ${authentication.item.name}`} backDisabled={!!busy.authentication}
      footer={<><Button disabled={!!busy.authentication} onClick={closeAuthentication}>{authentication.waiting ? "Close" : "Cancel"}</Button>
        <Button variant="primary" icon="external" busy={!!busy.authentication} onClick={authenticate}>{authentication.waiting ? "Open browser" : "Continue in browser"}</Button></>}>
      {authentication.waiting ? <p className="integration-auth-progress" role="status"><Spinner/>Complete sign-in in your browser. This connection updates automatically.</p>
        : <><p className="guard-description">Sign in to the service and review the access it requests.</p>
          <Disclosure summary="Use a registered OAuth client" className="integration-additional">
            <Field label="OAuth client ID" help="Only needed if this service requires a pre-registered OAuth client."><input id="integration-oauth-client" className="text-input"
              autoComplete="off" spellCheck={false} value={authentication.clientId} onChange={event => setAuthentication({...authentication, clientId: event.target.value})}/></Field>
          </Disclosure></>}
    </Modal>}
    {deleting && <Modal title={`Uninstall ${deleting.name}?`} onClose={() => { if (!busy.delete) setDeleting(null); }}
      footer={<><Button disabled={!!busy.delete} onClick={() => setDeleting(null)}>Cancel</Button><Button variant="danger" icon="trash" busy={!!busy.delete}
        onClick={() => void operation("delete", async () => { await api.integrationsDelete(deleting.id); setItems(current => current.filter(item => item.id !== deleting.id)); setDeleting(null); window.dispatchEvent(new Event("hstudio-integrations-changed")); onNotify("Plugin removed."); })}>Uninstall plugin</Button></>}>
      <p className="guard-description">Remove this connection and its saved credentials from hStudio. Your files and the service's account are kept.</p>
    </Modal>}
  </>;
}
