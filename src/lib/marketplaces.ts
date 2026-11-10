import { invoke } from "@tauri-apps/api/core";
import { isNative } from "./bridge";
import { publishAppTransfer } from "./transfers";
export type MarketplaceKind = "models" | "plugins" | "skills";
export interface MarketplaceSource {
  id: string;
  name: string;
  kind: MarketplaceKind;
  location: string;
  format: string;
  enabled: boolean;
  builtin: boolean;
  lastRefreshed: string | null;
  status: "notRefreshed" | "ready" | "error";
  error: string | null;
  entryCount: number;
}
export interface MarketplaceInput { id?: string; name: string; kind: MarketplaceKind; location: string; enabled: boolean }
export interface MarketplaceEntry {
  imageRepository?: string;
  id: string;
  sourceId: string;
  kind: MarketplaceKind;
  name: string;
  displayName?: string;
  description: string;
  shortDescription?: string;
  version: string;
  website: string;
  icon: string | null;
  compatible: boolean;
  setupNotes: string;
  revision: string;
  installed: boolean;
  enabled?: boolean | null;
  installedIntegrationIds: string[];
  installedSkillIds: string[];
  review: Record<string, unknown>;
}
export interface MarketplacePage { entries: MarketplaceEntry[]; nextCursor: string | null }
export interface MarketplaceInstallResult { kind: string; integrationIds?: string[]; skillIds?: string[]; sourceId?: string; entryId?: string }
async function call<T>(command: string, args: Record<string, unknown> = {}) {
  if (!isNative()) throw new Error("Manage marketplaces in the desktop app.");
  return invoke<T>(command, args);
}
export const marketplaceApi = {
  chooseFile: () => call<string | null>("marketplaces_choose_file"),
  list: () => call<MarketplaceSource[]>("marketplaces_list"),
  save: (marketplace: MarketplaceInput) => call<MarketplaceSource>("marketplaces_save", {marketplace}),
  remove: (id: string) => call<void>("marketplaces_remove", {id}),
  reorder: (kind: MarketplaceKind, sourceIds: string[]) => call<MarketplaceSource[]>("marketplaces_reorder", {kind, sourceIds}),
  sync: (kind: MarketplaceKind) => call<MarketplaceSource[]>("marketplaces_sync", {kind}),
  refresh: (id: string) => call<MarketplaceSource>("marketplaces_refresh", {id}),
  entries: (kind: MarketplaceKind, query = "", sourceId: string | null = null, cursor: string | null = null) => call<MarketplacePage>("marketplace_entries", {kind, query, sourceId, cursor}),
  detail: (entry: Pick<MarketplaceEntry, "sourceId" | "id">) => call<MarketplaceEntry>("marketplace_detail", {sourceId: entry.sourceId, entryId: entry.id}),
  setEnabled: (entry: MarketplaceEntry, enabled: boolean) => call<void>("marketplace_set_enabled", {sourceId: entry.sourceId, entryId: entry.id, enabled}),
  install: (entry: MarketplaceEntry) => call<MarketplaceInstallResult>("marketplace_install", {sourceId: entry.sourceId, entryId: entry.id, revision: entry.revision}),
};
/** Publish each source independently; a slow or failed catalog never hides ready results. */
export async function loadMarketplacePages<S, P>(sources: readonly S[], read: (source: S) => Promise<P>, onPage: (source: S, page: P) => void, onError: (source: S, error: unknown) => void): Promise<void> {
  await Promise.allSettled(sources.map(async source => {
    try {onPage(source, await read(source));}
    catch (error) {onError(source, error);}
  }));
}
/** Preserve each catalog's relevance order while grouping results by source priority. */
export function orderMarketplaceEntries<T extends {sourceId?: string | null; marketplaceSourceId?: string | null}>(entries: readonly T[], sources: readonly Pick<MarketplaceSource, "id">[]): T[] {
  const priority = new Map(sources.map((source, index) => [source.id, index]));
  return [...entries].sort((a, b) => (priority.get(a.sourceId ?? a.marketplaceSourceId ?? "") ?? Infinity) - (priority.get(b.sourceId ?? b.marketplaceSourceId ?? "") ?? Infinity));
}
export function moveMarketplaceSource<T extends {id: string}>(sources: readonly T[], id: string, targetIndex: number): T[] {
  const from = sources.findIndex(source => source.id === id);
  if (from < 0 || !Number.isInteger(targetIndex) || targetIndex < 0 || targetIndex >= sources.length) return [...sources];
  const moved = [...sources];
  const [source] = moved.splice(from, 1);
  moved.splice(targetIndex, 0, source);
  return moved;
}
export function marketplaceIcon(value?: string | null) {
  return value && /^data:image\/(?:png|jpeg|webp|gif);base64,[a-z0-9+/=]+$/i.test(value) ? value : undefined;
}
export function marketplaceLocation(value: string) {
  const location = value.trim();
  if (!location) throw new Error("Enter a marketplace URL or local file path.");
  if (/^https?:/i.test(location)) {
    let url: URL;
    try { url = new URL(location); } catch { throw new Error("Enter a complete HTTPS marketplace URL."); }
    if (url.protocol !== "https:" || url.username || url.password || url.hash || location.includes("#") || !url.hostname || url.port === "0")
      throw new Error("Use an HTTPS URL without credentials or a fragment.");
    const secretNames = new Set(["token", "api_key", "apikey", "key", "secret", "password", "authorization", "access_token"]);
    if ([...url.searchParams.keys()].some(key => secretNames.has(key.toLowerCase())))
      throw new Error("Keep credentials out of marketplace URLs.");
  } else if (!/^(?:\/|[A-Za-z]:[\\/]|\\\\)/.test(location)) {
    throw new Error("Use an HTTPS URL or an absolute local file path.");
  }
  return location;
}
export type TransferEvent = { id: string; label: string; kind: "plugin" | "skill"; state: "downloading" | "installing" | "checking" | "completed" | "failed"; message?: string; progress?: number };
export function reportTransfer(detail: TransferEvent) {
  publishAppTransfer(detail);
}
