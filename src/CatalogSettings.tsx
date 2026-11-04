import { MarketplaceManager } from "./MarketplaceManager";
import { useState } from "react";
import type { MarketplaceKind, MarketplaceSource } from "./lib/marketplaces";
import { Icon } from "./icons";
import { Button, Modal } from "./ui";
import "./catalog-controls.css";

export function CatalogSettings({kind, native, onNotify, onClose, onSourcesChanged, initialAdd = false, folders}: {
  kind: MarketplaceKind; native: boolean; onNotify: (message: string, error?: boolean) => void;
  onClose: () => void; onSourcesChanged?: (source?: MarketplaceSource) => void; initialAdd?: boolean;
  folders?: {paths: string[]; busy?: boolean; blockedReason?: string; onAdd: () => void; onRemove: (path: string) => void};
}) {
  const label = kind === "models" ? "Model" : kind === "plugins" ? "Plugin" : "Skill";
  const [marketplaceBusy, setMarketplaceBusy] = useState(false);
  const closingBlocked = marketplaceBusy || !!folders?.busy;
  return <Modal title={`${label} settings`} className="catalog-settings" onClose={() => { if (!closingBlocked) onClose(); }}
    footer={<Button disabled={closingBlocked} disabledReason="Wait for the settings update to finish." onClick={onClose}>Done</Button>}>
    {folders && <section className="catalog-settings-section">
      <header className="catalog-settings-heading"><h2>Model folders</h2><Button icon="plus" disabled={!native || folders.busy || !!folders.blockedReason}
        disabledReason={folders.blockedReason} onClick={folders.onAdd}>Add folder</Button></header>
      <p>Models in these folders appear automatically</p>
      <div className="catalog-folder-list">{folders.paths.map(path => <div className="catalog-folder-row" key={path}>
        <Icon name="folder"/><span>{path}</span><Button small icon="close" ariaLabel={`Remove ${path} from scanning`} title="Remove folder"
          disabled={folders.busy || !!folders.blockedReason} disabledReason={folders.blockedReason} onClick={() => folders.onRemove(path)}/>
      </div>)}</div>
    </section>}
    <MarketplaceManager embedded initialAdd={initialAdd} kind={kind} native={native} onNotify={onNotify}
      onClose={onClose} onSourcesChanged={onSourcesChanged} onBusyChange={setMarketplaceBusy}/>
  </Modal>;
}
