import { MarketplaceManager } from "./MarketplaceManager";
import { useState } from "react";
import type { MarketplaceKind, MarketplaceSource } from "./lib/marketplaces";
import { Icon } from "./icons";
import { Button, Modal, Tooltip } from "./ui";
import "./catalog-controls.css";

export function CatalogSettings({kind, native, onNotify, onClose, onSourcesChanged, initialAdd = false, folders}: {
  kind: MarketplaceKind; native: boolean; onNotify: (message: string, error?: boolean) => void;
  onClose: () => void; onSourcesChanged?: (source?: MarketplaceSource) => void; initialAdd?: boolean;
  folders?: {paths: string[]; busy?: boolean; choosing?: boolean; blockedReason?: string; onAdd: () => void | Promise<void>; onRemove: (path: string) => void};
}) {
  const label = kind === "models" ? "Model" : kind === "plugins" ? "Plugin" : "Skill";
  const [marketplaceBusy, setMarketplaceBusy] = useState(false);
  const [tab, setTab] = useState<"folders" | "marketplaces">(initialAdd ? "marketplaces" : "folders");
  const closingBlocked = marketplaceBusy || !!folders?.busy;
  return <Modal title={`${label} settings`} className="catalog-settings" onClose={() => { if (!closingBlocked) onClose(); }}
    footer={<Button disabled={closingBlocked} disabledReason="Wait for the settings update to finish." onClick={onClose}>Done</Button>}>
    {folders && <div className="tabs catalog-settings-tabs" role="tablist" aria-label="Model settings">
      <button type="button" className={`tab${tab === "folders" ? " active" : ""}`} role="tab" aria-selected={tab === "folders"} aria-controls="catalog-folders" id="catalog-folders-tab" onClick={() => setTab("folders")}>Folders</button>
      <button type="button" className={`tab${tab === "marketplaces" ? " active" : ""}`} role="tab" aria-selected={tab === "marketplaces"} aria-controls="catalog-marketplaces" id="catalog-marketplaces-tab" onClick={() => setTab("marketplaces")}>Marketplaces</button>
    </div>}
    {folders && <div className="catalog-settings-tab-panel" role="tabpanel" id="catalog-folders" aria-labelledby="catalog-folders-tab" hidden={tab !== "folders"}><section className="catalog-settings-section">
      <header className="catalog-settings-heading"><h2>Model folders</h2><Button icon="plus" disabled={!native || folders.busy || !!folders.blockedReason}
        disabledReason={folders.blockedReason} onClick={folders.onAdd}>{folders.choosing ? "Select folders…" : "Add folder"}</Button></header>
      <p>Models in these folders appear automatically</p>
      <div className="catalog-folder-list">{folders.paths.map(path => <div className="catalog-folder-row" key={path}>
        <Icon name="folder"/><Tooltip content={path} className="catalog-folder-path"><span>{path}</span></Tooltip><Button small icon="close" ariaLabel={`Remove ${path} from scanning`} title="Remove folder"
          disabled={folders.busy || !!folders.blockedReason} disabledReason={folders.blockedReason} onClick={() => folders.onRemove(path)}/>
      </div>)}</div>
    </section></div>}
    <div className="catalog-settings-tab-panel" role={folders ? "tabpanel" : undefined} id={folders ? "catalog-marketplaces" : undefined} aria-labelledby={folders ? "catalog-marketplaces-tab" : undefined} hidden={!!folders && tab !== "marketplaces"}>
    <MarketplaceManager embedded initialAdd={initialAdd} kind={kind} native={native} onNotify={onNotify}
      onClose={onClose} onSourcesChanged={onSourcesChanged} onBusyChange={setMarketplaceBusy} visible={!folders || tab === "marketplaces"}/>
    </div>
  </Modal>;
}
