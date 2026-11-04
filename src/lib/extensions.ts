import { invoke } from "@tauri-apps/api/core";
import { isNative } from "./bridge";
import type { MarketplaceEntry } from "./marketplaces";
export interface SkillDetail {
  id: string; name: string; description: string; displayName?: string; shortDescription?: string;
  icon?: string | null; enabled: boolean; content: string; files: string[];
  removable: boolean; builtin?: boolean; availability?: string; requirement?: string;
}
async function call<T>(command: string, args: Record<string, unknown>) {
  if (!isNative()) throw new Error("Manage extensions in the desktop app.");
  return invoke<T>(command, args);
}
export const extensionsApi = {
  installedPackages: () => call<MarketplaceEntry[]>("marketplace_installed", {}),
  uninstallPackage: (entry: Pick<MarketplaceEntry, "sourceId" | "id">) => call<{removedIntegrationIds: string[]; removedSkillIds: string[]; preservedSkillIds: string[]}>("marketplace_uninstall", {sourceId: entry.sourceId, entryId: entry.id}),
  setIntegrationEnabled: (id: string, enabled: boolean) => call<void>("integration_set_enabled", {id, enabled}),
  skillDetail: (id: string) => call<SkillDetail>("integration_skill_detail", {id}),
  setSkillEnabled: (id: string, enabled: boolean) => call<void>("integration_set_skill_enabled", {id, enabled}),
};

export type ExtensionFilter = "all" | "public" | "system" | "custom";
export type ExtensionOrigin = Exclude<ExtensionFilter, "all">;
export function extensionFilters(section: "plugins" | "skills"): ExtensionFilter[] {
  return section === "skills" ? ["all", "public", "system", "custom"] : ["all", "public", "custom"];
}
export function matchesExtensionFilter(filter: ExtensionFilter, origin: ExtensionOrigin) {
  return filter === "all" || filter === origin;
}
export function installedPackageKey(entry: {sourceId: string; id: string}) {
  return `package:${entry.sourceId}:${entry.id}`;
}
export function packageForInstalledId<T extends {sourceId: string; id: string; installedIntegrationIds: string[]; installedSkillIds: string[]}>(packages: T[], id: string) {
  return packages.find(entry => installedPackageKey(entry) === id || entry.installedIntegrationIds.includes(id) || entry.installedSkillIds.includes(id));
}
export function connectionCanEdit(
  item: {id: string; catalogId?: string | null},
  packages: {sourceId: string; id: string; installedIntegrationIds: string[]; installedSkillIds: string[]}[],
  sources: {id: string; builtin: boolean}[],
) {
  const owner = packageForInstalledId(packages, item.id);
  if (owner) return sources.some(source => source.id === owner.sourceId && !source.builtin);
  return !item.catalogId;
}
