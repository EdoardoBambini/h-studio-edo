import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Icon } from "./icons";
import { reportFieldError } from "./FieldErrors";
import { Spinner } from "./Spinner";
import { Badge, Button, Empty, Field, Modal, Switch } from "./ui";
import { marketplaceApi, marketplaceLocation, moveMarketplaceSource, type MarketplaceInput, type MarketplaceKind, type MarketplaceSource } from "./lib/marketplaces";
import { useMarketplaceSort } from "./lib/useMarketplaceSort";
import "./marketplace-manager.css";

export function MarketplaceManager({kind, native = true, onNotify, onClose, onSourcesChanged, initialAdd = false, embedded = false, onBusyChange, visible = true}: {
  kind: MarketplaceKind;
  native?: boolean;
  onNotify: (text: string, error?: boolean) => void;
  onClose: () => void;
  onSourcesChanged?: (source?: MarketplaceSource) => void;
  initialAdd?: boolean;
  embedded?: boolean;
  onBusyChange?: (busy: boolean) => void;
  visible?: boolean;
}) {
  const [sources, setSources] = useState<MarketplaceSource[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState<MarketplaceInput | null>(initialAdd ? {name: "", kind, location: "", enabled: true} : null);
  const [removing, setRemoving] = useState<MarketplaceSource | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const sorting = useRef(false);
  const [announcement, setAnnouncement] = useState("");
  const [closingBusy, setClosingBusy] = useState(false);
  const active = useRef(true), sequence = useRef(0), pending = useRef(false), syncing = useRef(false);
  const currentSources = useRef(sources), callbacks = useRef({onSourcesChanged, onBusyChange});
  callbacks.current = {onSourcesChanged, onBusyChange};
  const applySources = useCallback((values: MarketplaceSource[], notify = false) => {
    const filtered = values.filter(source => source.kind === kind);
    const changed = JSON.stringify(currentSources.current) !== JSON.stringify(filtered);
    currentSources.current = filtered;
    setSources(filtered); setError(null); setLoading(false);
    if (notify && changed) callbacks.current.onSourcesChanged?.();
  }, [kind]);
  const read = useCallback(async (notify = false) => {
    if (!native) { setLoading(false); return; }
    if (sorting.current) return;
    const request = ++sequence.current;
    try { const values = await marketplaceApi.list(); if (active.current && request === sequence.current && !pending.current && !sorting.current) applySources(values, notify); }
    catch (error) { if (active.current && request === sequence.current) setError(error instanceof Error ? error.message : String(error)); }
    finally { if (active.current && request === sequence.current) setLoading(false); }
  }, [native, applySources]);
  const latestRead = useRef(read);
  latestRead.current = read;
  const synchronize = useCallback(async () => {
    if (!native || syncing.current || pending.current || sorting.current) return;
    const request = sequence.current;
    syncing.current = true;
    try {
      const values = await marketplaceApi.sync(kind);
      if (active.current && request === sequence.current && !pending.current && !sorting.current) { sequence.current++; applySources(values, true); }
    } catch (error) {
      if (active.current && request === sequence.current && !pending.current && !sorting.current) setError(error instanceof Error ? error.message : String(error));
    } finally {
      syncing.current = false;
      // A focus/poll may supersede this response while its native cache was
      // still updating. Read that cache and propagate it to the browser too.
      if (active.current && request !== sequence.current && !pending.current && !sorting.current) void latestRead.current(true);
    }
  }, [native, kind, applySources]);
  useEffect(() => {
    active.current = true;
    return () => { active.current = false; sequence.current++; callbacks.current.onBusyChange?.(false); };
  }, []);
  useEffect(() => {
    if (!visible) return;
    const check = () => { if (document.visibilityState !== "hidden") { void read(true); void synchronize(); } };
    check();
    const timer = window.setInterval(check, 15_000);
    window.addEventListener("focus", check);
    document.addEventListener("visibilitychange", check);
    return () => { window.clearInterval(timer); window.removeEventListener("focus", check); document.removeEventListener("visibilitychange", check); };
  }, [visible, read, synchronize]);
  const lockClosing = (locked: boolean) => { setClosingBusy(locked); callbacks.current.onBusyChange?.(locked); };
  const operate = async (id: string, task: () => Promise<MarketplaceSource | void>) => {
    if (pending.current) return false;
    pending.current = true; sequence.current++; setBusy(id); lockClosing(true);
    try {
      const source = await task();
      callbacks.current.onSourcesChanged?.(source || undefined);
      return true;
    } catch (error) { if (active.current) onNotify(error instanceof Error ? error.message : String(error), true); return false; }
    finally {
      pending.current = false;
      if (active.current) { setBusy(null); lockClosing(false); await read(); }
    }
  };
  const save = () => {
    if (!draft) return;
    if (!draft.name.trim()) { reportFieldError("marketplace-name", "Enter a name for this marketplace."); return; }
    let location;
    try { location = marketplaceLocation(draft.location); } catch (error) { reportFieldError("marketplace-location", error instanceof Error ? error.message : String(error)); return; }
    void operate("save", async () => {
      const saved = await marketplaceApi.save({...draft, name: draft.name.trim(), location});
      if (active.current) { setDraft(null); onNotify("Marketplace saved."); }
      return saved;
    }).then(saved => {
      if (!saved) return;
      // Metadata checks never hold the modal's mutation/closing lock.
      void synchronize();
      if (initialAdd && !embedded && active.current) onClose();
    });
  };
  const chooseFile = async () => {
    if (pending.current) return;
    pending.current = true; setBusy("choose-file"); lockClosing(true);
    try { const location = await marketplaceApi.chooseFile(); if (location && active.current) setDraft(current => current ? {...current, location} : null); }
    catch (error) { if (active.current) onNotify(error instanceof Error ? error.message : String(error), true); }
    finally { pending.current = false; if (active.current) { setBusy(null); lockClosing(false); } }
  };
  const move = (id: string, targetIndex: number) => {
    if (!native || pending.current) return;
    const before = currentSources.current, next = moveMarketplaceSource(before, id, targetIndex);
    if (next.every((source, index) => source.id === before[index]?.id)) return;
    currentSources.current = next; setSources(next);
    const source = next.find(source => source.id === id)!;
    void operate("reorder", async () => {
      const saved = await marketplaceApi.reorder(kind, next.map(source => source.id));
      if (active.current) { applySources(saved); setAnnouncement(`${source.name} moved to position ${targetIndex + 1} of ${next.length}.`); }
    });
  };
  const sort = useMarketplaceSort({disabled: !native || !!busy || !visible || !!draft || !!removing, active: sorting, onMove: move});
  const label = kind === "models" ? "Models" : kind === "skills" ? "Skills" : "Plugins";
  return <MarketplaceSurface embedded={embedded} headerActions={embedded && !draft && !removing ? <Button icon="plus" disabled={!native || !!busy} onClick={() => setDraft({name: "", kind, location: "", enabled: true})}>Add marketplace</Button> : undefined} title={draft ? draft.id ? "Edit marketplace" : "Add marketplace" : removing ? `Remove ${removing.name}?` : "Marketplaces"}
    className="marketplace-manager" onClose={() => { if (!closingBusy) { if (draft) { if (initialAdd && !draft.id && !embedded) onClose(); else setDraft(null); } else if (removing) setRemoving(null); else onClose(); } }}
    description={!embedded && !draft && !removing ? `${label} sources used by this app` : undefined}
    footer={draft ? <><Button disabled={!!busy} onClick={() => { if (initialAdd && !draft.id && !embedded) onClose(); else setDraft(null); }}>Cancel</Button><Button variant="primary" busy={busy === "save"} disabled={!!busy && busy !== "save"} onClick={save} validate>Save marketplace</Button></>
      : removing ? <><Button disabled={!!busy} onClick={() => setRemoving(null)}>Cancel</Button><Button variant="danger" icon="trash" busy={busy === "remove"}
        onClick={() => void operate("remove", async () => { await marketplaceApi.remove(removing.id); if (active.current) setRemoving(null); onNotify("Marketplace removed."); })}>Remove marketplace</Button></>
      : embedded ? undefined : <><Button icon="plus" disabled={!native || !!busy} onClick={() => setDraft({name: "", kind, location: "", enabled: true})}>Add marketplace</Button><Button onClick={onClose} disabled={closingBusy}>Done</Button></>}>
    {draft ? <fieldset className="marketplace-form" disabled={!!busy}>
      <Field label="Name"><input id="marketplace-name" className="text-input" value={draft.name} maxLength={120} required onChange={event => setDraft({...draft, name: event.target.value})}/></Field>
      <div className="form-field"><label htmlFor="marketplace-location">Location</label><div className="marketplace-location-row"><input id="marketplace-location" className="text-input" value={draft.location} required spellCheck={false}
        placeholder="https://github.com/owner/marketplace" onChange={event => setDraft({...draft, location: event.target.value})}/><Button icon="folder" variant="marketplace-browse-file" title="Choose marketplace file" ariaLabel="Choose marketplace file" onClick={() => void chooseFile()}/></div><p className="form-help">An HTTPS marketplace URL, a GitHub repository URL, or a local marketplace file</p></div>
      <div className="marketplace-enabled"><div><h3>Use this marketplace</h3><p>Include this source in discovery results</p></div><Switch label="Use this marketplace" checked={draft.enabled} onChange={() => setDraft({...draft, enabled: !draft.enabled})}/></div>
    </fieldset> : removing ? <p className="guard-description">Remove this source from discovery. Installed models, plugins and skills are kept.</p>
      : loading ? <div className="marketplace-loading"><Spinner/>Loading marketplaces…</div>
      : error && !sources.length ? <Empty icon="alert" title="Could not load marketplaces">{error}</Empty>
      : !sources.length ? <Empty icon="globe" title="No marketplaces added"/>
      : <><p className="marketplace-order-help">Drag sources to set their discovery order</p><span id={`marketplace-sort-help-${kind}`} className="marketplace-announcement">Press Space to pick up a marketplace, use arrow keys to move, then Enter to drop. Escape cancels.</span><div className="marketplace-source-list" role="list">{sources.map((source, index) => <article className={`surface-inset marketplace-source${sort.dragging === source.id ? " is-dragging" : ""}`} key={source.id}
        data-sort-id={source.id} role="listitem" aria-roledescription="sortable marketplace" tabIndex={native && !busy ? 0 : undefined}
        aria-describedby={`marketplace-sort-help-${kind}`} aria-posinset={index + 1} aria-setsize={sources.length}
        style={sort.style(index)} {...sort.bind(source.id)}>
        <div className="marketplace-source-main"><Icon name="globe"/><div><div className="marketplace-source-title"><h3>{source.name}</h3>{source.builtin && <Badge tone="neutral">Default</Badge>}</div>
          <p>{source.location}</p><small>{!source.enabled ? "Disabled" : source.status === "ready" ? ["huggingface", "mcp-registry"].includes(source.format) ? "Live catalog" : `${source.entryCount} ${source.entryCount === 1 ? "entry" : "entries"}` : source.status === "error" ? "Retrying automatically" : "Checking catalog…"}</small>
        </div><Switch label={`Use ${source.name}`} checked={source.enabled} disabled={!!busy || !native} disabledReason="Wait for the marketplace update to finish."
          onChange={() => void operate(source.id, async () => { await marketplaceApi.save({id: source.id, name: source.name, kind: source.kind, location: source.location, enabled: !source.enabled}); }).then(() => void synchronize())}/></div>
        {source.enabled && source.error && <p className="marketplace-source-error">{source.error}</p>}
        {!source.builtin && <div className="marketplace-source-actions">
          <Button small icon="settings" title={`Edit ${source.name}`} ariaLabel={`Edit ${source.name}`} disabled={!!busy || !native} onClick={() => setDraft({id: source.id, name: source.name, kind: source.kind, location: source.location, enabled: source.enabled})}/>
            <Button small icon="trash" title={`Remove ${source.name}`} ariaLabel={`Remove ${source.name}`} variant="danger" disabled={!!busy || !native} onClick={() => setRemoving(source)}/>
        </div>}
      </article>)}</div><span className="marketplace-announcement" role="status" aria-live="polite">{sort.announcement || announcement}</span></>}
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
