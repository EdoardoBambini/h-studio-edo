import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "./icons";
import { reportFieldError } from "./FieldErrors";
import { Spinner } from "./Spinner";
import { Badge, Button, Empty, Field, Modal, Switch } from "./ui";
import { marketplaceApi, marketplaceLocation, type MarketplaceInput, type MarketplaceKind, type MarketplaceSource } from "./lib/marketplaces";
import "./marketplace-manager.css";

export function MarketplaceManager({kind, native = true, onNotify, onClose, onSourcesChanged, initialAdd = false, embedded = false, onBusyChange}: {
  kind: MarketplaceKind;
  native?: boolean;
  onNotify: (text: string, error?: boolean) => void;
  onClose: () => void;
  onSourcesChanged?: (source?: MarketplaceSource) => void;
  initialAdd?: boolean;
  embedded?: boolean;
  onBusyChange?: (busy: boolean) => void;
}) {
  const [sources, setSources] = useState<MarketplaceSource[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState<MarketplaceInput | null>(initialAdd ? {name: "", kind, location: "", enabled: true} : null);
  const [removing, setRemoving] = useState<MarketplaceSource | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [closingBusy, setClosingBusy] = useState(false);
  const active = useRef(true), sequence = useRef(0), pending = useRef(false);
  const read = useCallback(async () => {
    if (!native) { setLoading(false); return; }
    const request = ++sequence.current;
    try { const values = await marketplaceApi.list(); if (active.current && request === sequence.current) { setSources(values.filter(source => source.kind === kind)); setError(null); } }
    catch (error) { if (active.current && request === sequence.current) setError(error instanceof Error ? error.message : String(error)); }
    finally { if (active.current && request === sequence.current) setLoading(false); }
  }, [native, kind]);
  useEffect(() => { active.current = true; void read(); return () => { active.current = false; sequence.current++; }; }, [read]);
  const lockClosing = (locked: boolean) => { setClosingBusy(locked); onBusyChange?.(locked); };
  const operate = async (id: string, task: () => Promise<MarketplaceSource | void>, blocksClosing = true) => {
    if (pending.current) return;
    pending.current = true; setBusy(id); lockClosing(blocksClosing);
    try {
      const source = await task();
      if (active.current) await read();
      // The cache can finish refreshing after this dialog was dismissed.
      // Its owning catalog must still invalidate the old discovery results.
      onSourcesChanged?.(source || undefined);
    }
    catch (error) { if (active.current) onNotify(error instanceof Error ? error.message : String(error), true); }
    finally { pending.current = false; if (active.current) { setBusy(null); lockClosing(false); } }
  };
  const save = () => {
    if (!draft) return;
    if (!draft.name.trim()) { reportFieldError("marketplace-name", "Enter a name for this marketplace."); return; }
    let location;
    try { location = marketplaceLocation(draft.location); } catch (error) { reportFieldError("marketplace-location", error instanceof Error ? error.message : String(error)); return; }
    void operate("save", async () => {
      const saved = await marketplaceApi.save({...draft, name: draft.name.trim(), location});
      // Saving is complete; fetching the catalog must not keep this dialog open.
      if (active.current) { setDraft(null); lockClosing(false); }
      let refreshError: string | undefined;
      if (saved.enabled) { try { await marketplaceApi.refresh(saved.id); } catch (error) { refreshError = error instanceof Error ? error.message : String(error); } }
      if (active.current) {
        onNotify(refreshError ? `Marketplace saved. ${refreshError}` : "Marketplace saved.", !!refreshError);
        if (initialAdd && !embedded) onClose();
      }
      return saved;
    });
  };
  const chooseFile = async () => {
    if (pending.current) return;
    pending.current = true; setBusy("choose-file"); lockClosing(true);
    try { const location = await marketplaceApi.chooseFile(); if (location && active.current) setDraft(current => current ? {...current, location} : null); }
    catch (error) { onNotify(error instanceof Error ? error.message : String(error), true); }
    finally { pending.current = false; if (active.current) { setBusy(null); lockClosing(false); } }
  };
  const label = kind === "models" ? "Models" : kind === "skills" ? "Skills" : "Plugins";
  return <MarketplaceSurface embedded={embedded} headerActions={embedded && !draft && !removing ? <Button icon="plus" disabled={!native || !!busy} onClick={() => setDraft({name: "", kind, location: "", enabled: true})}>Add marketplace</Button> : undefined} title={draft ? draft.id ? "Edit marketplace" : "Add marketplace" : removing ? `Remove ${removing.name}?` : "Marketplaces"}
    className="marketplace-manager" onClose={() => { if (!closingBusy) { if (draft) { if (initialAdd && !draft.id && !embedded) onClose(); else setDraft(null); } else if (removing) setRemoving(null); else onClose(); } }}
    description={!embedded && !draft && !removing ? `${label} sources used by this app.` : undefined}
    footer={draft ? <><Button disabled={!!busy} onClick={() => { if (initialAdd && !draft.id && !embedded) onClose(); else setDraft(null); }}>Cancel</Button><Button variant="primary" busy={busy === "save"} disabled={!!busy && busy !== "save"} onClick={save} validate>Save marketplace</Button></>
      : removing ? <><Button disabled={!!busy} onClick={() => setRemoving(null)}>Cancel</Button><Button variant="danger" icon="trash" busy={busy === "remove"}
        onClick={() => void operate("remove", async () => { await marketplaceApi.remove(removing.id); if (active.current) setRemoving(null); onNotify("Marketplace removed."); })}>Remove marketplace</Button></>
      : embedded ? undefined : <><Button icon="plus" disabled={!native || !!busy} onClick={() => setDraft({name: "", kind, location: "", enabled: true})}>Add marketplace</Button><Button onClick={onClose} disabled={closingBusy}>Done</Button></>}>
    {draft ? <fieldset className="marketplace-form" disabled={!!busy}>
      <Field label="Name"><input id="marketplace-name" className="text-input" value={draft.name} maxLength={120} required onChange={event => setDraft({...draft, name: event.target.value})}/></Field>
      <div className="form-field"><label htmlFor="marketplace-location">Location</label><div className="marketplace-location-row"><input id="marketplace-location" className="text-input" value={draft.location} required spellCheck={false}
        placeholder="https://github.com/owner/marketplace" onChange={event => setDraft({...draft, location: event.target.value})}/><Button icon="folder" variant="marketplace-browse-file" title="Choose marketplace file" ariaLabel="Choose marketplace file" onClick={() => void chooseFile()}/></div><p className="form-help">An HTTPS marketplace URL, a GitHub repository URL, or a local marketplace file.</p></div>
      <div className="marketplace-enabled"><div><h3>Use this marketplace</h3><p>Include this source in discovery results.</p></div><Switch label="Use this marketplace" checked={draft.enabled} onChange={() => setDraft({...draft, enabled: !draft.enabled})}/></div>
    </fieldset> : removing ? <p className="guard-description">Remove this source from discovery. Installed models, plugins and skills are kept.</p>
      : loading ? <div className="marketplace-loading"><Spinner/>Loading marketplaces…</div>
      : error ? <Empty icon="alert" title="Could not load marketplaces" action={<Button small icon="refresh" onClick={() => void read()}>Try again</Button>}>{error}</Empty>
      : !sources.length ? <Empty icon="globe" title="No marketplaces added"/>
      : <div className="marketplace-source-list">{sources.map(source => <article className="marketplace-source" key={source.id}>
        <div className="marketplace-source-main"><Icon name="globe"/><div><div className="marketplace-source-title"><h3>{source.name}</h3>{source.builtin && <Badge tone="neutral">Default</Badge>}</div>
          <p>{source.location}</p><small>{source.status === "ready" ? ["huggingface", "mcp-registry"].includes(source.format) ? "Live catalog" : `${source.entryCount} ${source.entryCount === 1 ? "entry" : "entries"}` : source.status === "error" ? "Refresh failed" : "Not refreshed"}</small>
        </div><Switch label={`Use ${source.name}`} checked={source.enabled} disabled={!!busy} disabledReason="Wait for the marketplace update to finish."
          onChange={() => void operate(source.id, async () => { await marketplaceApi.save({id: source.id, name: source.name, kind: source.kind, location: source.location, enabled: !source.enabled}); })}/></div>
        {source.error && <p className="marketplace-source-error">{source.error}</p>}
        <div className="marketplace-source-actions"><Button small icon="refresh" busy={busy === source.id} disabled={!source.enabled || (!!busy && busy !== source.id)} disabledReason={!source.enabled ? "Enable this marketplace before refreshing it." : undefined}
          onClick={() => void operate(source.id, async () => { const refreshed = await marketplaceApi.refresh(source.id); if (active.current) onNotify("Marketplace refreshed."); return refreshed; }, false)}>Refresh</Button>
          {!source.builtin && <><Button small icon="settings" disabled={!!busy} onClick={() => setDraft({id: source.id, name: source.name, kind: source.kind, location: source.location, enabled: source.enabled})}>Edit</Button>
            <Button small icon="trash" variant="danger" disabled={!!busy} onClick={() => setRemoving(source)}>Remove</Button></>}
        </div>
      </article>)}</div>}
  </MarketplaceSurface>;
}

function MarketplaceSurface({embedded, headerActions, title, description, footer, children, className, onClose}: {
  embedded: boolean; headerActions?: ReactNode; title: string; description?: string; footer?: ReactNode;
  children?: ReactNode; className?: string; onClose: () => void;
}) {
  if (!embedded) return <Modal title={title} description={description} footer={footer} className={className} onClose={onClose}>{children}</Modal>;
  return <section className="catalog-settings-section marketplace-settings-section">
    <header className="catalog-settings-heading"><h2>{title}</h2>{headerActions}</header>
    {description && <p>{description}</p>}<div className="marketplace-settings-body">{children}</div>
    {footer && <div className="marketplace-settings-actions">{footer}</div>}
  </section>;
}
