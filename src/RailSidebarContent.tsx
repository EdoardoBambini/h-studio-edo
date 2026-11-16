import { useEffect, useRef, useState } from "react";
import { api } from "./lib/bridge";
import type { AgentProject, AgentSession } from "./lib/agent";
import type { AppLocation, AppPage } from "./lib/navigation";
import type { ImageCatalogEntry, ScannedModel, Settings } from "./lib/types";
import { modelDefault, imageDefault } from "./lib/modelConfigurations";
import { SETTINGS_GROUPS, searchSettingsSections, settingsSection } from "./lib/settingsNavigation";
import { manualChapterForSection, manualDocument, searchManualChapters, type ManualChapter } from "./lib/manual";
import { manualTopics } from "./lib/manualTopics";
import { extensionsApi, installedPackageKey } from "./lib/extensions";
import { marketplaceApi, marketplaceIcon, orderMarketplaceEntries, type MarketplaceEntry } from "./lib/marketplaces";
import type { McpIntegration } from "./lib/integrations";
import type { AgentSkill } from "./lib/agent";
import { HomeSidebar } from "./HomeSidebar";
import { Icon, type IconName } from "./icons";
import { SidebarSearchHeader } from "./SidebarSearchHeader";
import { SidebarTitle } from "./SidebarTitle";
import "./rail-sidebar-content.css";

export interface SidebarPreviewSelection {
  location: AppLocation;
  model?: {kind: "text" | "image"; id: string};
  extension?: {section: "plugins" | "skills"; selectedId: string};
  newChat?: boolean;
}

type ExtensionData = {packages: MarketplaceEntry[]; connections: McpIntegration[]; skills: (AgentSkill & {builtin?: boolean; displayName?: string; icon?: string | null})[]};

export interface RailSidebarData {
  chats: {sessions: AgentSession[]; projects: AgentProject[]} | null;
  extensions: ExtensionData | null;
  chapters: ManualChapter[];
  failure: boolean;
}

/** Owned by the persistent preview host, so leaving a button never discards
    an in-flight read or the short-lived sidebar index cache. */
export function useRailSidebarData(page: AppPage | undefined, native: boolean): RailSidebarData {
  const [chats, setChats] = useState<{sessions: AgentSession[]; projects: AgentProject[]} | null>(null);
  const [extensions, setExtensions] = useState<ExtensionData | null>(null);
  const [chapters, setChapters] = useState<ManualChapter[]>([]);
  const [failures, setFailures] = useState<Partial<Record<AppPage,boolean>>>({});
  const fetched = useRef<Record<string, number>>({});
  const pending = useRef(new Set<AppPage>());
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  useEffect(() => {
    if (!page || !["help","agent","integrations"].includes(page) || !native && page !== "help" || pending.current.has(page)
      || fetched.current[page] && Date.now() - fetched.current[page] < 3000) return;
    pending.current.add(page);
    setFailures(current => ({...current,[page]:false}));
    const failed = () => { if (alive.current) setFailures(current => ({...current,[page]:true})); };
    const finished = () => { pending.current.delete(page); fetched.current[page] = Date.now(); };
    if (page === "help") void import("../docs/USER_MANUAL.md?raw").then(result => {
      if (alive.current) setChapters(manualDocument(result.default).chapters);
    }).catch(failed).finally(finished);
    if (native && page === "agent") void Promise.allSettled([api.agentSessions(), api.agentProjects()]).then(([sessions, projects]) => {
      if (!alive.current) return;
      setChats({sessions:sessions.status === "fulfilled" ? sessions.value : [], projects:projects.status === "fulfilled" ? projects.value : []});
      if (sessions.status === "rejected" || projects.status === "rejected") failed();
    }).finally(finished);
    if (native && page === "integrations") void Promise.allSettled([
      extensionsApi.installedPackages(), api.integrationsList(), api.integrationSkills(), marketplaceApi.list(),
    ]).then(([packages, connections, skills, sources]) => {
      if (!alive.current) return;
      setExtensions({packages:orderMarketplaceEntries(packages.status === "fulfilled" ? packages.value : [], sources.status === "fulfilled" ? sources.value : []),
        connections:connections.status === "fulfilled" ? connections.value : [], skills:skills.status === "fulfilled" ? skills.value : []});
      if ([packages, connections, skills, sources].some(result => result.status === "rejected")) failed();
    }).finally(finished);
    // Finish read-only requests into this component's cache even after the
    // pointer leaves; rapid hover changes must not discard data then skip retry.
  }, [page, native]);
  return {chats,extensions,chapters,failure:!!page && !!failures[page]};
}

export function RailSidebarContent({page, native, location, settings, models, imageModels, onSelect, data}: {
  page: AppPage;
  native: boolean;
  location: AppLocation;
  settings: Settings;
  models: ScannedModel[];
  imageModels: ImageCatalogEntry[];
  onSelect: (selection: SidebarPreviewSelection) => void;
  data: RailSidebarData;
}) {
  const [search, setSearch] = useState({page,value:""});
  const query = search.page === page ? search.value : "";
  const setQuery = (value: string) => setSearch({page,value});
  useEffect(() => { setSearch({page,value:""}); }, [page]);
  const {chats,extensions,chapters,failure} = data;
  const choose = onSelect;
  const nav = (next: AppLocation) => choose({location:next});
  const contains = (text: string) => text.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase());
  const row = (id: string, label: string, destination: SidebarPreviewSelection, icon?: IconName, image?: string | null, className?: string, current = false) =>
    <button key={id} type="button" className={className} aria-current={current ? "location" : undefined} onClick={() => choose(destination)}>
      {image ? <img className="workspace-item-icon" src={image} alt=""/> : icon ? <Icon name={icon}/> : null}<SidebarTitle title={label}/>
    </button>;
  const title = page === "agent" ? "hChat" : page === "library" ? "Models"
    : page === "integrations" ? "Extensions" : page === "help" ? "User manual" : page === "settings" ? "Settings" : "Home";
  let content;
  if (page === "overview" || page === "connections") {
    content = <HomeSidebar preview page={location.page} onNavigate={page => nav({page})}/>;
  } else {
    let body;
    if (page === "library") body = <><h3>On this computer</h3>
      {models.map(model => row(model.id, modelDefault(settings.modelProfiles, model.path, model.defaultConfigurationId)?.name || model.name,
        {location:{page:"library"},model:{kind:"text",id:model.id}}, model.isAuxiliary ? "plug" : "model"))}
      {imageModels.map(model => row(model.id, imageDefault(settings.imageProfiles ?? [],model.id)?.name || model.name,
        {location:{page:"library"},model:{kind:"image",id:model.id}}, "image"))}
      {!models.length && !imageModels.length && <p className="workspace-empty">No models added.</p>}</>;
    if (page === "settings") {
      const matches = searchSettingsSections(query);
      const active = location.page === "settings" ? settingsSection(location.section).id : undefined;
      body = <>{SETTINGS_GROUPS.map(group => {
        const sections = matches.filter(item => item.group === group.id);
        return sections.length ? <div key={group.id} className="settings-index-group">
          {row(group.id,group.title,{location:{page:"settings",section:sections[0].id}},group.icon,undefined,"settings-group-title")}
          {sections.map(item => row(item.id,item.title,{location:{page:"settings",section:item.id}},undefined,undefined,"settings-index-section",active === item.id))}
        </div> : null;
      })}{!matches.length && <p className="workspace-empty" role="status">No matching settings</p>}</>;
    }
    if (page === "help") {
      const activeChapter = location.page === "help" ? manualChapterForSection(chapters,location.section) : undefined;
      const matches = searchManualChapters(chapters,query);
      body = <>
        {!query.trim() && row("overview","Overview",{location:{page:"help"}},"grid",undefined,undefined,location.page === "help" && !activeChapter)}
        {matches.map(chapter => <div key={chapter.id} className="manual-index-topic">
          {row(chapter.id,chapter.title,{location:{page:"help",section:chapter.id}},manualTopics[chapter.title]?.icon || "file",undefined,undefined,activeChapter?.id === chapter.id && location.section === chapter.id)}
          {activeChapter?.id === chapter.id && chapter.sections.filter(section => section.level === 3).map(section =>
            row(section.id,section.title,{location:{page:"help",section:section.id}},undefined,undefined,"manual-subsection",location.section === section.id))}
        </div>)}
        {!!chapters.length && !matches.length && <p className="manual-search-empty" role="status">No matching topics</p>}
      </>;
    }
    if (page === "agent") {
      const sessions = chats?.sessions.filter(item => contains(`${item.title} ${item.projectName || ""}`)) ?? [];
      const sessionRow = (chat: AgentSession, prefix: string) => <div key={`${prefix}:${chat.id}`}
        className={`agent-session-row${location.page === "agent" && location.chatId === chat.id ? " selected" : ""}`}>
        <button type="button" className="agent-session-item" aria-current={location.page === "agent" && location.chatId === chat.id ? "page" : undefined}
          onClick={() => choose({location:{page:"agent",chatId:chat.id}})}>
          <span className="agent-session-title"><SidebarTitle title={chat.title}/></span>
        </button>
      </div>;
      body = <>
        <h3 className="preview-chat-section">Projects</h3>
        {chats?.projects.filter(project => contains(project.name) || sessions.some(chat => chat.projectId === project.id)).map(project => <div key={project.id} className="agent-project-group disclosure">
          <div className="disclosure-heading"><button type="button" className="disclosure-trigger"
            onClick={() => choose({location:{page:"agent",chatId:chats.sessions.find(chat => chat.projectId === project.id)?.id ?? null}})}>
            <span className="disclosure-label"><Icon name="folderOpen"/><SidebarTitle title={project.name}/></span>
          </button></div>
          <div className="agent-project-chats">{sessions.filter(chat => chat.projectId === project.id).map(chat => sessionRow(chat,project.id))}</div>
        </div>)}
        <h3 className="preview-chat-section">Recents</h3>
        {sessions.map(chat => sessionRow(chat,"recent"))}
        {!sessions.length && <p className="workspace-empty">{failure ? "Open hChat to view conversations." : native && !chats ? "Loading chats…" : query.trim() ? "No matching chats" : "Your conversations will appear here."}</p>}
      </>;
    }
    if (page === "integrations") {
      const packageConnections = new Set(extensions?.packages.flatMap(item => item.installedIntegrationIds || []));
      const packageSkills = new Set(extensions?.packages.flatMap(item => item.installedSkillIds || []));
      const connections = extensions?.connections.filter(item => !packageConnections.has(item.id)) ?? [];
      const skills = extensions?.skills.filter(item => !item.builtin && !item.id.startsWith("builtin:") && !packageSkills.has(item.id)) ?? [];
      body = <>
        <nav className="plugins-primary-navigation" aria-label="Browse capabilities">
          {row("plugins","Plugins",{location:{page:"integrations",section:"plugins"}},"plug",undefined,undefined,location.page === "integrations" && location.section !== "skills")}
          {row("skills","Skills",{location:{page:"integrations",section:"skills"}},"file",undefined,undefined,location.page === "integrations" && location.section === "skills")}
        </nav>
        <h3>Installed</h3>
        <nav className="plugins-installed-navigation" aria-label="Installed plugins and skills">
        {extensions?.packages.map(item => row(installedPackageKey(item),item.displayName || item.name,
          {location:{page:"integrations",section:item.kind === "skills" ? "skills" : "plugins"},extension:{section:item.kind === "skills" ? "skills" : "plugins",selectedId:installedPackageKey(item)}},item.kind === "skills" ? "file" : "plug",marketplaceIcon(item.icon)))}
        {connections.map(item => row(item.id,item.name,
          {location:{page:"integrations",section:"plugins"},extension:{section:"plugins",selectedId:item.id}},"plug",marketplaceIcon(item.icon)))}
        {skills.map(item => row(item.id,item.displayName || item.name,
          {location:{page:"integrations",section:"skills"},extension:{section:"skills",selectedId:item.id}},"file",marketplaceIcon(item.icon)))}
        {!extensions && <p>{failure ? "Open Extensions to view installed items." : native ? "Loading extensions…" : "No plugins or skills installed."}</p>}
        {extensions && !extensions.packages.length && !connections.length && !skills.length && <p>No plugins or skills installed.</p>}
        </nav>
      </>;
    }
    const sidebarClass = page === "agent" ? "agent-sessions" : page === "settings" ? "settings-sidebar" : page === "help" ? "manual-sidebar" : page === "integrations" ? "plugins-sidebar" : "models-sidebar";
    content = <aside className={`section-sidebar workspace-sidebar rail-sidebar-content ${sidebarClass}`} aria-label={title}><div className="section-sidebar-inner">
      {page === "agent" ? <>
        <div className="agent-sidebar-header">
          <SidebarSearchHeader key={page} title={title} placeholder="Search chats..." query={query} onQueryChange={setQuery}/>
          {row("new","New chat",{location:{page:"agent",chatId:null},newChat:true},"compose")}
        </div>
        <div className="agent-sidebar-scroll"><nav aria-label="hChat conversations">{body}</nav></div>
      </> : <>
        {["help","settings"].includes(page)
          ? <SidebarSearchHeader key={page} title={title} placeholder={page === "help" ? "Search topics..." : "Search settings..."} query={query} onQueryChange={setQuery}/>
          : <h2>{title}</h2>}
        {page === "integrations" || page === "library" ? body : <nav aria-label={page === "help" ? "Manual sections" : "Settings contents"}>{body}</nav>}
      </>}
    </div></aside>;
  }
  return content;
}
