import { Children, isValidElement, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import manual from "../docs/USER_MANUAL.md?raw";
import { manualHeadingId, manualLink, manualSections } from "./lib/manual";
import "./chat-markdown.css";
import "./user-manual.css";

function plainText(children: ReactNode): string {
  return Children.toArray(children).map(child => isValidElement<{children?: ReactNode}>(child)
    ? plainText(child.props.children) : String(child ?? "")).join("");
}

/** The primary guide ships with the app and remains readable offline. */
export function UserManual({sidebarOpen = true, appVersion,selectedSection,onNavigateSection}: {sidebarOpen?: boolean; appVersion?: string;selectedSection?:string;onNavigateSection?:(id:string)=>void}) {
  const scroll = useRef<HTMLDivElement>(null);
  const sections = useMemo(() => manualSections(manual), []);
  const [active, setActive] = useState(sections[0]?.id || "");
  // Keep the Markdown file's contents list for GitHub; the app uses its sidebar.
  const body = useMemo(() => manual.replace(/^## Contents\s*\n[\s\S]*?(?=^## )/m, ""), []);
  const openSection = (id: string) => {
    const host = scroll.current;
    const heading = document.getElementById(id);
    if (!host || !heading) return;
    host.scrollTo({top: host.scrollTop + heading.getBoundingClientRect().top - host.getBoundingClientRect().top - 20,
      behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth"});
    heading.tabIndex = -1;
    heading.focus({preventScroll: true});
    setActive(id);
  };
  useEffect(()=>{if(selectedSection)openSection(selectedSection);},[selectedSection]);
  useEffect(() => {
    const host = scroll.current;
    if (!host) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      const top = host.getBoundingClientRect().top + 40;
      const section = sections.filter(item => {
        const heading = document.getElementById(item.id);
        return heading && heading.getBoundingClientRect().top <= top;
      }).at(-1) || sections[0];
      if (section) setActive(section.id);
    };
    const schedule = () => { if (!frame) frame = requestAnimationFrame(update); };
    host.addEventListener("scroll", schedule, {passive: true});
    update();
    return () => { host.removeEventListener("scroll", schedule); cancelAnimationFrame(frame); };
  }, [sections]);
  const components = useMemo<Components>(() => ({
    h1: ({ children }) => <h1 id={`manual-${manualHeadingId(plainText(children))}`}>{children}</h1>,
    h2: ({ children }) => <h2 id={`manual-${manualHeadingId(plainText(children))}`}>{children}</h2>,
    h3: ({ children }) => <h3 id={`manual-${manualHeadingId(plainText(children))}`}>{children}</h3>,
    a: ({ children, href }) => {
      if (!href) return <span>{children}</span>;
      const section = href.startsWith("#manual-");
      return <a href={href} target={section ? undefined : "_blank"} rel={section ? undefined : "noopener noreferrer"}
        onClick={section ? event => {
          event.preventDefault();
          onNavigateSection?.(decodeURIComponent(href.slice(1)));
          openSection(decodeURIComponent(href.slice(1)));
        } : undefined}>{children}</a>;
    },
    table: ({ children }) => <div className="chat-markdown-table"><table>{children}</table></div>,
  }), [onNavigateSection]);
  return <div className="manual-workspace">
    <aside id="manual-index" className={`manual-sidebar${sidebarOpen ? "" : " is-collapsed"}`}
      aria-label="Manual contents" aria-hidden={!sidebarOpen} inert={!sidebarOpen}>
      <h2>Contents</h2>
      <nav aria-label="Manual sections">{sections.map(section =>
        <a key={section.id} href={`#${section.id}`} className={section.level === 3 ? "manual-subsection" : undefined}
          aria-current={active === section.id ? "location" : undefined}
          onClick={event => { event.preventDefault(); onNavigateSection?.(section.id); openSection(section.id); }}>{section.title}</a>
      )}</nav>
    </aside>
    <div className="manual-scroll" ref={scroll}>
      <article className="user-manual chat-markdown" aria-label="User manual">
        <ReactMarkdown remarkPlugins={[remarkGfm]} components={components} urlTransform={manualLink}>{body}</ReactMarkdown>
      </article>
      {appVersion && <footer className="page-version" aria-label="App version">hStudio {appVersion}</footer>}
    </div>
  </div>;
}
