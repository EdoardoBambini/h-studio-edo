import { Children, isValidElement, useEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "./icons";
import { PageHeading } from "./ui";
import { SidebarSearchHeader } from "./SidebarSearchHeader";
import { hasRememberedLocationScroll } from "./lib/navigation";
import "./settings-workspace.css";

import { SETTINGS_SECTIONS, SETTINGS_GROUPS as GROUPS, settingsSection, type SettingsSectionId } from "./lib/settingsNavigation";

export function SettingsSection({ id, children }: { id: SettingsSectionId; children: ReactNode }) {
  return <section id={`settings-${id}`} className="settings-section" aria-label={SETTINGS_SECTIONS.find(section => section.id === id)!.title}>{children}</section>;
}

export function SettingsWorkspace({ sidebarOpen, section, onNavigate, children, appVersion, floating, notice }: {
  sidebarOpen: boolean;
  section?: string;
  onNavigate: (id: SettingsSectionId) => void;
  children: ReactNode;
  appVersion: string;
  floating?: ReactNode;
  notice?: ReactNode;
}) {
  const current = settingsSection(section);
  const group = GROUPS.find(group => group.id === current.group)!;
  const [query, setQuery] = useState("");
  const [activeSection, setActiveSection] = useState<SettingsSectionId>(current.id);
  const [anchorRequest, setAnchorRequest] = useState(0);
  const requestedAnchor = useRef<SettingsSectionId | null>(null);
  const anchorSelection = useRef<{id: SettingsSectionId; top: number; height: number; viewport: number} | null>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const terms = query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
  const matches = SETTINGS_SECTIONS.filter(item => terms.every(term => `${item.title} ${GROUPS.find(group => group.id === item.group)!.title} ${item.terms}`.toLocaleLowerCase().includes(term)));
  const active = SETTINGS_SECTIONS.some(item => item.group === group.id && item.id === activeSection) ? activeSection : current.id;
  const select = (id: SettingsSectionId) => { requestedAnchor.current = id; setActiveSection(id); setAnchorRequest(value => value + 1); setQuery(""); onNavigate(id); };
  useEffect(() => {
    const node = scroll.current;
    if (!node) return;
    if (requestedAnchor.current !== current.id) anchorSelection.current = null;
    const frame = requestAnimationFrame(() => {
      if (requestedAnchor.current !== current.id && hasRememberedLocationScroll({page: "settings", section: current.id})) {
        // Two short destinations can share the same clamped scroll position,
        // so history restoration does not always emit a scroll event.
        setActiveSection(current.id);
        return;
      }
      const target = node.querySelector<HTMLElement>(`#settings-${current.id}`);
      node.scrollTo({top: target ? node.scrollTop + target.getBoundingClientRect().top - node.getBoundingClientRect().top - 20 : 0, behavior: "instant"});
      // A short section may not reach the viewport's top. Keep an explicit
      // destination selected until the user scrolls, even if this jump clamps.
      anchorSelection.current = target ? {id: current.id, top: node.scrollTop, height: node.scrollHeight, viewport: node.clientHeight} : null;
      setActiveSection(current.id);
      requestedAnchor.current = null;
    });
    return () => cancelAnimationFrame(frame);
  }, [current.id, anchorRequest]);
  useEffect(() => {
    const node = scroll.current;
    if (!node) return;
    const sections = SETTINGS_SECTIONS.filter(item => item.group === group.id)
      .flatMap(item => { const element = node.querySelector<HTMLElement>(`#settings-${item.id}`); return element ? [{id: item.id, element}] : []; });
    if (!sections.length) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      if (requestedAnchor.current) return;
      const pinned = anchorSelection.current;
      const bounds = node.getBoundingClientRect();
      if (pinned && (pinned.height !== node.scrollHeight || pinned.viewport !== node.clientHeight)) {
        const target = sections.find(item => item.id === pinned.id)?.element.getBoundingClientRect();
        // Expanding/collapsing a card or resizing can clamp scrollTop without
        // a scroll gesture. Preserve the chosen section while it stays visible.
        if (target && target.bottom > bounds.top && target.top < bounds.bottom) {
          pinned.top = node.scrollTop;
          pinned.height = node.scrollHeight;
          pinned.viewport = node.clientHeight;
        }
      }
      if (pinned && Math.abs(node.scrollTop - pinned.top) < 1 && sections.some(item => item.id === pinned.id)) {
        setActiveSection(pinned.id); return;
      }
      anchorSelection.current = null;
      const threshold = bounds.top + 40;
      const atBottom = node.scrollTop > 0 && node.scrollHeight > node.clientHeight + 1
        && node.scrollTop + node.clientHeight >= node.scrollHeight - 2;
      const visible = atBottom ? sections.at(-1)! : sections.filter(item => item.element.getBoundingClientRect().top <= threshold).at(-1) || sections[0];
      setActiveSection(visible.id);
    };
    const schedule = () => { if (!frame) frame = requestAnimationFrame(update); };
    const releaseAnchor = () => { anchorSelection.current = null; schedule(); };
    const scrollInput = (event: Event) => {
      // Scrolling/editing a field is not a request to move the settings page.
      // If it chains into the page, the real scroll position clears the pin.
      if (event.defaultPrevented || event.target instanceof Element && event.target.closest('input,textarea,select,[contenteditable="true"],[role="combobox"]')) return;
      releaseAnchor();
    };
    const key = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !["ArrowDown", "ArrowUp", "PageDown", "PageUp", "Home", "End", " "].includes(event.key)) return;
      if (event.target instanceof Element && event.target.closest('input,textarea,select,button,a,[contenteditable="true"],[role="combobox"]')) return;
      releaseAnchor();
    };
    node.addEventListener("scroll", schedule, {passive: true});
    node.addEventListener("wheel", scrollInput, {passive: true});
    node.addEventListener("touchmove", scrollInput, {passive: true});
    node.addEventListener("keydown", key);
    const observer = new ResizeObserver(schedule);
    observer.observe(node);
    sections.forEach(item => observer.observe(item.element));
    const layout = node.querySelector(".settings-layout");
    if (layout) observer.observe(layout);
    schedule();
    return () => {
      cancelAnimationFrame(frame); observer.disconnect();
      node.removeEventListener("scroll", schedule); node.removeEventListener("wheel", scrollInput);
      node.removeEventListener("touchmove", scrollInput); node.removeEventListener("keydown", key);
    };
  }, [group.id]);
  return <div className={`workspace settings-workspace${sidebarOpen ? "" : " sidebar-is-collapsed"}`}>
    <aside className={`section-sidebar workspace-sidebar settings-sidebar${sidebarOpen ? "" : " is-collapsed"}`} aria-label="Settings sections" aria-hidden={!sidebarOpen} inert={!sidebarOpen}>
      <div className="section-sidebar-inner">
        <SidebarSearchHeader title="Settings" placeholder="Search settings..." query={query} onQueryChange={setQuery}/>
        <nav aria-label="Settings contents">
          {GROUPS.map(item => {
            const sections = matches.filter(section => section.group === item.id);
            if (!sections.length) return null;
            return <div className="settings-index-group" key={item.id}>
              <button type="button" className="settings-group-title" onClick={() => select(sections[0].id)}><Icon name={item.icon}/><span>{item.title}</span></button>
              {sections.map(child => <button type="button" key={child.id} className="settings-index-section" aria-current={active === child.id ? "location" : undefined} onClick={() => select(child.id)}>{child.title}</button>)}
            </div>;
          })}
          {!matches.length && <p className="workspace-empty" role="status">No matching settings</p>}
        </nav>
      </div>
    </aside>
    <div className="workspace-scroll settings-scroll" data-workspace-scroll="settings" ref={scroll}>
      <PageHeading title={group.title} description={group.description}/>
      {notice}
      <div className="settings-layout">
        {Children.toArray(children).filter(child => isValidElement<{id?: string}>(child) && SETTINGS_SECTIONS.some(item => item.id === child.props.id && item.group === group.id))}
      </div>
      <footer className="page-version" aria-label="App version">hStudio {appVersion}</footer>
    </div>
    {floating}
  </div>;
}
