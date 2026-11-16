import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api } from "./lib/bridge";
import { extensionsApi, installedPackageKey, packageForInstalledId } from "./lib/extensions";
import { chatReferenceHref, extensionChatReference, PAGE_CHAT_REFERENCES, parseChatReference, type ChatReferenceDestination, type ChatReferenceTarget } from "./lib/chatReferences";
export type { ChatReferenceTarget, ChatReferenceDestination } from "./lib/chatReferences";
interface ReferenceEntry {kind: "skill" | "plugin"; id: string; name: string; description: string; icon?: string | null}
interface ReferenceContext {targets: ChatReferenceTarget[]; open: (href: string) => void; sessionId?: string; remote?: boolean}
const NO_CONTEXT: ReferenceContext = {targets: [], open: () => {}};
const Context = createContext<ReferenceContext>(NO_CONTEXT);
export const useChatReferences = () => useContext(Context);
const IMAGE_SKILL: ReferenceEntry = {kind: "skill", id: "builtin:image-generation", name: "Image generation", description: "Generate images with a local model or a remote image service"};

/** Resolves UI references without adding an object catalog to the model's prompt. */
export function ChatReferenceProvider({children, targets = [], sessionId, remote = false, enabled = true, onOpen, onNotify}: {
  children: ReactNode; targets?: ChatReferenceTarget[]; sessionId?: string; remote?: boolean; enabled?: boolean;
  onOpen?: (destination: ChatReferenceDestination) => boolean | void;
  onNotify: (message: string, error?: boolean) => void;
}) {
  const [catalog, setCatalog] = useState<ReferenceEntry[]>([IMAGE_SKILL]);
  const handlers = useRef({onOpen, onNotify});
  handlers.current = {onOpen, onNotify};
  // Provider polls can replace otherwise identical snapshots. Preserve the
  // context identity so a status update does not rerender every history item.
  const targetKey = useMemo(() => JSON.stringify(targets), [targets]);
  const stableTargets = useRef({key: targetKey, value: targets});
  if (stableTargets.current.key !== targetKey) stableTargets.current = {key: targetKey, value: targets};
  const knownTargets = stableTargets.current.value;
  useEffect(() => {
    if (!enabled || remote) return;
    let current = true, epoch = 0;
    const refresh = () => {
      const version = ++epoch;
      void Promise.allSettled([api.integrationSkills(), api.integrationsList(), extensionsApi.installedPackages()]).then(([skills, plugins, packages]) => {
      if (!current || version !== epoch) return;
      const installed = packages.status === "fulfilled" && Array.isArray(packages.value) ? packages.value : [];
      const entries: ReferenceEntry[] = skills.status === "fulfilled" && Array.isArray(skills.value) ? skills.value.map(skill => ({
        kind: "skill", id: skill.id, name: (skill as typeof skill & {displayName?: string}).displayName || (skill.id === "builtin:image-generation" ? "Image generation" : skill.name), description: skill.description,
      })) : [IMAGE_SKILL];
      if (plugins.status === "fulfilled" && Array.isArray(plugins.value)) entries.push(...plugins.value.filter(plugin => !packageForInstalledId(installed, plugin.id)).map(plugin => ({kind: "plugin" as const, id: plugin.id, name: plugin.name, description: plugin.description})));
      entries.push(...installed.filter(entry => entry.kind === "plugins").map(entry => ({kind: "plugin" as const, id: installedPackageKey(entry), name: entry.displayName || entry.name, description: entry.shortDescription || entry.description})));
      setCatalog(previous => JSON.stringify(previous) === JSON.stringify(entries) ? previous : entries);
    });
    };
    refresh();
    window.addEventListener("hstudio-integrations-changed", refresh);
    window.addEventListener("hstudio-marketplaces-changed", refresh);
    return () => {
      current = false;
      window.removeEventListener("hstudio-integrations-changed", refresh);
      window.removeEventListener("hstudio-marketplaces-changed", refresh);
    };
  }, [enabled, remote]);
  const references = useMemo(() => remote ? [] : [...PAGE_CHAT_REFERENCES, ...catalog.map(extensionChatReference), ...knownTargets], [catalog, knownTargets, remote]);
  const open = useCallback((href: string) => {
    if (remote) return;
    const {onOpen, onNotify} = handlers.current;
    const destination = parseChatReference(href);
    if (!destination) {onNotify("This reference is unavailable.", true); return;}
    const target = references.find(item => item.href === href || item.href === chatReferenceHref(destination.kind, destination.id));
    if (destination.kind !== "page" && !target) {onNotify("This item is no longer available.", true); return;}
    if (!onOpen || onOpen(destination) === false) onNotify("This reference is unavailable.", true);
  }, [references, remote]);
  const context = useMemo(() => ({targets: references, open, sessionId, remote}), [references, open, sessionId, remote]);
  return <Context.Provider value={context}>{children}</Context.Provider>;
}
