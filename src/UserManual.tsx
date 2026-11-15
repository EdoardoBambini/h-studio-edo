import { Children, createContext, isValidElement, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import manual from "../docs/USER_MANUAL.md?raw";
import { Icon, type IconName } from "./icons";
import { SidebarSearchHeader } from "./SidebarSearchHeader";
import { hasRememberedLocationScroll } from "./lib/navigation";
import { manualActionForLabel, manualChapterForSection, manualDocument, manualHeadingId, manualLink, searchManualChapters, type ManualAction } from "./lib/manual";
import "./chat-markdown.css";
import "./user-manual.css";

function plainText(children: ReactNode): string {
  return Children.toArray(children).map(child => isValidElement<{children?: ReactNode}>(child)
    ? plainText(child.props.children) : String(child ?? "")).join("");
}

const topics: Record<string, {icon: IconName; description: string}> = {
  "First conversation": {icon: "message", description: "Download a model, enable a profile and send your first message"},
  "Navigating the app": {icon: "compass", description: "Use pages, sidebars and history, and choose your appearance"},
  "Finding and managing models": {icon: "model", description: "Choose files, manage downloads and use existing model folders"},
  "API profiles and inference settings": {icon: "apiProfile", description: "Set context, devices, sampling and model lifetime"},
  "Using the chat": {icon: "compose", description: "Manage conversations, projects and remote models"},
  "Tools, permissions and skills": {icon: "hand", description: "Choose what the agent can do and when it asks for approval"},
  "Extensions: plugins and skills": {icon: "blocks", description: "Install, connect and manage plugins and skills"},
  "Context and token usage": {icon: "layers", description: "Understand the context ring, usage and automatic compaction"},
  "Connecting a harness": {icon: "network", description: "Use your API profiles from another harness"},
  "Chat from another device": {icon: "chatSharing", description: "Open this computer’s chats over LAN or Tailscale"},
  "Startup and closing the app": {icon: "monitor", description: "Set startup behavior and availability before login"},
  "Performance and memory": {icon: "memory", description: "Read resource usage and configure memory protection"},
  "Updates and data": {icon: "download", description: "Update the app and keep your models and conversations"},
  "Troubleshooting": {icon: "help", description: "Find the next step for a loading, connection or tool error"},
};
const quickTopics = ["First conversation", "Finding and managing models", "Connecting a harness", "Chat from another device"];
const InsideManualLink = createContext(false);

/** One offline source, presented as task guides instead of one continuous document. */
export function UserManual({sidebarOpen = true, appVersion, selectedSection, onNavigateSection, onOpenAction, unavailableActions = []}: {
  sidebarOpen?: boolean;
  appVersion?: string;
  selectedSection?: string;
  onNavigateSection?: (id: string | undefined) => void;
  onOpenAction?: (action: ManualAction) => void;
  unavailableActions?: ManualAction[];
}) {
  const scroll = useRef<HTMLDivElement>(null);
  const document = useMemo(() => manualDocument(manual), []);
  const [localSection, setLocalSection] = useState<string>();
  const section = onNavigateSection ? selectedSection : selectedSection ?? localSection;
  const chapter = manualChapterForSection(document.chapters, section);
  const [active, setActive] = useState(section || "");
  const [query, setQuery] = useState("");
  const [anchorRequest, setAnchorRequest] = useState(0);
  const requestedAnchor = useRef<{id: string | undefined} | null>(null);
  const matches = useMemo(() => searchManualChapters(document.chapters, query), [document, query]);
  const selectSection = (id: string | undefined) => {
    requestedAnchor.current = {id};
    setAnchorRequest(value => value + 1);
    if (onNavigateSection) onNavigateSection(id);
    else setLocalSection(id);
    setActive(id || "");
  };
  // Snapshot polling refreshes App callbacks. Keep Markdown component identities
  // stable so focused inline links and text selection survive those refreshes.
  const controls = useRef({onOpenAction, unavailableActions, chapterId:chapter?.id, selectSection});
  controls.current = {onOpenAction, unavailableActions, chapterId:chapter?.id, selectSection};
  useEffect(() => {
    const host = scroll.current;
    if (!host) return;
    const frame = requestAnimationFrame(() => {
      // App's history restorer owns saved positions. An anchor jump must not
      // replace that position when returning from another page or dialog link.
      const explicit = requestedAnchor.current?.id === section && requestedAnchor.current !== null;
      if (!explicit && onNavigateSection && hasRememberedLocationScroll({page:"help",section})) {
        setActive(section || "");
        return;
      }
      const heading = section ? host.querySelector<HTMLElement>(`[id="${CSS.escape(section)}"]`) : null;
      host.scrollTo({top: heading ? host.scrollTop + heading.getBoundingClientRect().top - host.getBoundingClientRect().top - 20 : 0, behavior: "instant"});
      requestedAnchor.current = null;
      setActive(section || "");
      if (heading) { heading.tabIndex = -1; heading.focus({preventScroll: true}); }
    });
    return () => cancelAnimationFrame(frame);
  }, [section, anchorRequest]);
  useEffect(() => {
    const host = scroll.current;
    if (!host || !chapter) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      const top = host.getBoundingClientRect().top + 40;
      const current = chapter.sections.filter(item => {
        const heading = host.querySelector<HTMLElement>(`[id="${CSS.escape(item.id)}"]`);
        return heading && heading.getBoundingClientRect().top <= top;
      }).at(-1) || chapter.sections[0];
      if (current) setActive(current.id);
    };
    const schedule = () => { if (!frame) frame = requestAnimationFrame(update); };
    host.addEventListener("scroll", schedule, {passive: true});
    update();
    return () => { host.removeEventListener("scroll", schedule); cancelAnimationFrame(frame); };
  }, [chapter]);
  const components = useMemo<Components>(() => ({
    h1: ({ children }) => <h1 id={`manual-${manualHeadingId(plainText(children))}`}>{children}</h1>,
    h2: ({ children }) => {
      const id = `manual-${manualHeadingId(plainText(children))}`;
      return controls.current.chapterId === id ? <h1 id={id}>{children}</h1> : <h2 id={id}>{children}</h2>;
    },
    h3: ({ children }) => <h2 id={`manual-${manualHeadingId(plainText(children))}`}>{children}</h2>,
    strong: ({children}) => {
      const insideLink = useContext(InsideManualLink);
      const label = plainText(children);
      const action = manualActionForLabel(label);
      return !insideLink && action && controls.current.onOpenAction ? <button type="button" className="manual-inline-control"
        aria-label={`Open ${label}`} disabled={controls.current.unavailableActions.includes(action)}
        onClick={() => controls.current.onOpenAction?.(action)}>{children}<Icon name="arrow" /></button> : <strong>{children}</strong>;
    },
    a: ({ children, href }) => {
      if (!href) return <span>{children}</span>;
      const sectionLink = href.startsWith("#manual-");
      return <InsideManualLink.Provider value={true}><a href={href} target={sectionLink ? undefined : "_blank"} rel={sectionLink ? undefined : "noopener noreferrer"}
        onClick={sectionLink ? event => {
          event.preventDefault();
          controls.current.selectSection(decodeURIComponent(href.slice(1)));
        } : undefined}>{children}{!sectionLink && <Icon name="external" />}</a></InsideManualLink.Provider>;
    },
    table: ({ children }) => <div className="chat-markdown-table"><table>{children}</table></div>,
  }), []);
  const render = (markdown: string) => <ReactMarkdown remarkPlugins={[remarkGfm]} components={components} urlTransform={manualLink}>{markdown}</ReactMarkdown>;
  const openTopic = (title: string) => {
    const target = document.chapters.find(item => item.title === title);
    if (target) selectSection(target.id);
  };
  const flowNode = (action: ManualAction, icon: IconName, title: string, description: string) => {
    const body = <><Icon name={icon}/><strong>{title}</strong><span>{description}</span></>;
    return onOpenAction ? <button type="button" className="surface-inset" onClick={() => onOpenAction(action)} disabled={unavailableActions.includes(action)}>{body}</button> : <div className="surface-inset">{body}</div>;
  };
  return <div className="manual-workspace">
    <aside id="manual-index" className={`section-sidebar manual-sidebar${sidebarOpen ? "" : " is-collapsed"}`}
      aria-label="Manual contents" aria-hidden={!sidebarOpen} inert={!sidebarOpen}>
      <div className="section-sidebar-inner"><SidebarSearchHeader title="User manual" placeholder="Search topics..." query={query} onQueryChange={setQuery}/>
      <nav aria-label="Manual sections">
        {!query.trim() && <a href="#manual-overview" aria-current={!chapter ? "page" : undefined}
          onClick={event => {event.preventDefault(); selectSection(undefined);}}><Icon name="grid"/><span>Overview</span></a>}
        {matches.map(item => <div key={item.id} className="manual-index-topic">
          <a href={`#${item.id}`} aria-current={chapter?.id === item.id && active === item.id ? "location" : undefined}
            onClick={event => {event.preventDefault(); selectSection(item.id);}}>
            <Icon name={topics[item.title]?.icon || "file"}/><span>{item.title}</span>
          </a>
          {chapter?.id === item.id && item.sections.filter(child => child.level === 3).map(child =>
            <a key={child.id} href={`#${child.id}`} className="manual-subsection" aria-current={active === child.id ? "location" : undefined}
              onClick={event => {event.preventDefault(); selectSection(child.id);}}>{child.title}</a>)}
        </div>)}
        {!matches.length && <p className="manual-search-empty" role="status">No matching topics</p>}
      </nav></div>
    </aside>
    <div className="manual-scroll" ref={scroll}>
      <article className={`user-manual chat-markdown${chapter ? " manual-topic" : " manual-overview"}`} aria-label="User manual">
        {chapter ? <>
          <button type="button" className="manual-breadcrumb" onClick={() => selectSection(undefined)}><Icon name="arrowLeft"/>User manual</button>
          <div className="manual-topic-icon" aria-hidden="true"><Icon name={topics[chapter.title]?.icon || "file"}/></div>
          {render(chapter.markdown)}
          <nav className="manual-topic-next" aria-label="Other manual topics">
            {document.chapters.slice(Math.max(0, document.chapters.indexOf(chapter) - 1), document.chapters.indexOf(chapter) + 2)
              .filter(item => item.id !== chapter.id).map(item => {
                const previous = document.chapters.indexOf(item) < document.chapters.indexOf(chapter);
                return <button type="button" key={item.id} className={`surface-card ${previous ? "is-previous" : "is-next"}`}
                  aria-label={`${previous ? "Previous" : "Next"} topic: ${item.title}`} onClick={() => selectSection(item.id)}>
                  <Icon name={previous ? "arrowLeft" : topics[item.title]?.icon || "file"}/><span>{item.title}</span>
                  <Icon name={previous ? topics[item.title]?.icon || "file" : "arrowRight"}/>
                </button>;
              })}
          </nav>
        </> : <>
          <div id="manual-overview">{render(document.introduction)}</div>
          <div className="manual-quick-topics" aria-label="Quick guides">{quickTopics.map(title => <button type="button" className="surface-card" key={title} onClick={() => openTopic(title)}>
            <Icon name={topics[title].icon}/><span><strong>{title}</strong><span>{topics[title].description}</span></span><Icon name="arrowRight"/>
          </button>)}</div>
          <section className="surface-card manual-concept" aria-label="How models reach the chat">
            <h2>From model file to conversation</h2>
            <div className="manual-model-flow">
              {flowNode("models", "model", "Model", "The GGUF files on disk")}
              <Icon name="arrowRight"/>
              {flowNode("profiles", "apiProfile", "API profile", "A model, alias and inference settings")}
              <Icon name="arrowRight"/>
              <div className="surface-inset"><Icon name="message"/><strong>Conversation</strong><span className="manual-client-links">
                {onOpenAction ? <><button type="button" onClick={() => onOpenAction("chat")}>hChat</button><span>or</span><button type="button" onClick={() => onOpenAction("connections")}>a harness</button></> : "hChat or a harness"}
              </span></div>
            </div>
            <p>Sending a message loads the model when needed. Selecting it or opening a chat does not.</p>
          </section>
          <section className="manual-browse" aria-label="All manual topics">
            <h2>Browse the manual</h2>
            <div className="manual-topic-grid">{document.chapters.filter(item => !quickTopics.includes(item.title)).map(item => <button type="button" className="surface-card" key={item.id} onClick={() => selectSection(item.id)}>
              <Icon name={topics[item.title]?.icon || "file"}/><span><strong>{item.title}</strong><span>{topics[item.title]?.description}</span></span><Icon name="chevron"/>
            </button>)}</div>
          </section>
        </>}
      </article>
      {appVersion && <footer className="page-version" aria-label="App version">hStudio {appVersion}</footer>}
    </div>
  </div>;
}
