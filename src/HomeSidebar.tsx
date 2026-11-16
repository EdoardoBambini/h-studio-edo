import type { ReactNode } from "react";
import { Icon } from "./icons";
import type { AppPage } from "./lib/navigation";

export const HOME_PAGES = [
  {id: "overview", label: "Overview", icon: "home"},
  {id: "connections", label: "API access", icon: "network"},
] as const;
export type HomePage = (typeof HOME_PAGES)[number]["id"];

/** Shared by the docked workspace and the navigation rail's static preview. */
export function HomeSidebar({sidebarOpen = true, page, onNavigate, preview = false}: {
  sidebarOpen?: boolean;
  page: AppPage;
  onNavigate: (page: HomePage) => void;
  preview?: boolean;
}) {
  return <aside id={preview ? undefined : "home-sidebar"}
    className={`section-sidebar workspace-sidebar home-sidebar${!sidebarOpen && !preview ? " is-collapsed" : ""}`}
    aria-label="Home" aria-hidden={!sidebarOpen && !preview} inert={!sidebarOpen && !preview}>
    <div className="section-sidebar-inner">
      <h2>Home</h2>
      {HOME_PAGES.map(item => <button key={item.id} type="button"
        aria-current={page === item.id ? "page" : undefined} onClick={() => onNavigate(item.id)}>
        <Icon name={item.icon}/><span>{item.label}</span>
      </button>)}
    </div>
  </aside>;
}

export function HomeWorkspace({page, sidebarOpen, onNavigate, appVersion, children}: {
  page: HomePage;
  sidebarOpen: boolean;
  onNavigate: (page: HomePage) => void;
  appVersion: string;
  children: ReactNode;
}) {
  return <div className="workspace home-workspace">
    <HomeSidebar page={page} sidebarOpen={sidebarOpen} onNavigate={onNavigate}/>
    <div className="workspace-scroll" data-workspace-scroll={`home-${page}`}>
      {children}
      <footer className="page-version" aria-label="App version">hStudio {appVersion}</footer>
    </div>
  </div>;
}
