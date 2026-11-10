import type { RuntimeDeviceReport } from "./lib/runtimeDevices";
import { useEffect, useRef, useState } from "react";
import { useAutomaticReadRetry } from "./lib/useAutomaticReadRetry";
import { modelCatalogAvailability } from "./lib/modelCatalog";
import { Discover } from "./Discover";
import { ImageDownloadDialog, InstalledImageModels } from "./ImageModels";
import { CatalogAddMenu, CatalogHeader, CatalogItemMenu } from "./CatalogControls";
import { CatalogSettings } from "./CatalogSettings";
import {
  marketplaceApi,
  loadMarketplacePages,
  marketplaceIcon,
  orderMarketplaceEntries,
  type MarketplaceEntry,
  type MarketplaceSource,
} from "./lib/marketplaces";
import type {
  AppSnapshot,
  DownloadJob,
  ScannedModel,
  Settings,
} from "./lib/types";
import { Icon } from "./icons";
import { Button, Empty, Modal, Select, bytes } from "./ui";
import { Spinner } from "./Spinner";
import "./models.css";

type ModelFilter = "all" | "downloaded" | "imported";
let remembered = { query: "", filter: "all" as ModelFilter };
export function Models({
  native,
  sidebarOpen,
  models,
  imageModels = [],
  imageRuntimeReady = false,
  imageBackends,
  imageGpuCount,
  settings,
  system,
  runtimeReport = null,
  downloads,
  downloadsReady,
  downloadError,
  onNotify,
  onRefresh,
  onDelete,
  deleteReason,
  foldersBusy = false,
  choosingFolder = false,
  blockedReason,
  onAddFolders,
  onRemoveFolder,
  onCreateProfile,
  profileReason,
  onDetails,
  selectedId,
  onNavigate,
  appVersion,
}: {
  native: boolean;
  sidebarOpen: boolean;
  models: ScannedModel[];
  imageModels?: AppSnapshot["imageModels"];
  imageRuntimeReady?: boolean;
  imageBackends?: AppSnapshot["imageBackends"];
  imageGpuCount?: AppSnapshot["imageGpuCount"];
  settings: Settings;
  system: AppSnapshot["system"] | null;
  runtimeReport?: RuntimeDeviceReport | null;
  downloads: DownloadJob[];
  downloadsReady: boolean;
  downloadError?: string | null;
  onNotify: (text: string, error?: boolean) => void;
  onRefresh: () => Promise<void>;
  onDelete: (model: ScannedModel) => void;
  deleteReason: (model: ScannedModel) => string | undefined;
  foldersBusy?: boolean;
  choosingFolder?: boolean;
  blockedReason?: string;
  onAddFolders: () => void | Promise<void>;
  onRemoveFolder: (path: string) => void;
  onCreateProfile: (model: ScannedModel) => void;
  profileReason: (model: ScannedModel) => string | undefined;
  onDetails: (model: ScannedModel) => void;
  selectedId?: string;
  onNavigate: (itemId?: string) => void;
  appVersion: string;
}) {
  const [query, setQuery] = useState(remembered.query),
    [filter, setFilter] = useState<ModelFilter>(remembered.filter);
  const [marketplaces, setMarketplaces] = useState(false),
    [addingMarketplace, setAddingMarketplace] = useState(false);
  const [sourceOrder, setSourceOrder] = useState<MarketplaceSource[]>([]);
  const [sources, setSources] = useState<MarketplaceSource[]>([]),
    [source, setSource] = useState("");
  const [hfEnabled, setHfEnabled] = useState(false),
    [sourcesReady, setSourcesReady] = useState(!native);
  const [entries, setEntries] = useState<MarketplaceEntry[]>([]),
    [more, setMore] = useState<Record<string, string>>({}),
    [loading, setLoading] = useState(false),
    [error, setError] = useState<string | null>(null),
    [epoch, setEpoch] = useState(0);
  const [hubStatus, setHubStatus] = useState("");
  const [review, setReview] = useState<MarketplaceEntry | null>(null),
    [installing, setInstalling] = useState(false);
  const [imageReview, setImageReview] = useState<NonNullable<AppSnapshot["imageModels"]>[number] | null>(null);
  const [imageDownloadRepo, setImageDownloadRepo] = useState<string | null>(null);
  const installedImageRepos = new Set(imageModels.filter(item => !item.repairNeeded).map(item => item.repo));
  const request = useRef(0), catalogContext = useRef("");
  const searching = query.trim().length > 0;
  const effectiveFilter = searching ? "all" : filter;
  const effectiveSource = searching ? "" : source;
  remembered = { query, filter };
  useEffect(() => {
    if (!native) return;
    let active = true;
    void marketplaceApi
      .list()
      .then((items) => {
        if (active) {
          const enabledSources = items.filter((item) => item.kind === "models" && item.enabled);
          setSourceOrder(items.filter(item => item.kind === "models"));
          setSource((current) => current && !enabledSources.some((item) => item.id === current) ? "" : current);
          setSources(
            items.filter(
              (item) => item.kind === "models" && item.enabled && !item.builtin,
            ),
          );
          setHfEnabled(
            items.some((item) => item.id === "huggingface" && item.enabled),
          );
          setSourcesReady(true);
        }
      })
      .catch((error) => {
        if (active) {
          setError(String(error));
          setSourcesReady(true);
        }
      });
    return () => {
      active = false;
    };
  }, [native, epoch]);
  useEffect(() => {
    const version = ++request.current;
    const context = `${query}\n${effectiveSource}\n${effectiveFilter}`;
    if (catalogContext.current !== context) {catalogContext.current = context;setEntries([]);}
    else setEntries(current => current.filter(entry => sources.some(item => item.id === entry.sourceId) && (!effectiveSource || entry.sourceId === effectiveSource)));
    setMore({});
    setError(null);
    if (!native || !sources.length || effectiveFilter !== "all") {
      setLoading(false);
      return;
    }
    setLoading(true);
    const selectedSources = effectiveSource
      ? sources.filter((item) => item.id === effectiveSource)
      : sources;
    const timer = setTimeout(() => {
      const failures = new Map<string, string>();
      void loadMarketplacePages(selectedSources, item => marketplaceApi.entries("models", query, item.id), (item, page) => {
        if (version !== request.current) return;
        setEntries(current => [...current.filter(entry => entry.sourceId !== item.id), ...page.entries]);
        setMore(current => {const next = {...current};if (page.nextCursor) next[item.id] = page.nextCursor;else delete next[item.id];return next;});
      }, (item, error) => {
        if (version !== request.current) return;
        failures.set(item.id, `${item.name}: ${String(error)}`);
        setError(selectedSources.flatMap(source => failures.has(source.id) ? [failures.get(source.id)!] : []).join(" · "));
      }).finally(() => {if (version === request.current) setLoading(false);});
    }, 300);
    return () => {
      request.current++;
      clearTimeout(timer);
    };
  }, [query, sources, effectiveSource, effectiveFilter, native]);
  useAutomaticReadRetry({enabled: native, identity: `${query.trim()}:${effectiveSource}:${effectiveFilter}`, error, pending: loading,
    retry: () => {setEpoch(value => value + 1);}});
  const downloaded = new Set([
    ...downloads
      .filter((job) => job.state === "completed" && job.path)
      .map((job) => job.path!),
    ...models
      .filter((model) => !!model.downloadSha256)
      .map((model) => model.path),
  ]);
  const orderedModels = orderMarketplaceEntries(models, sourceOrder);
  const local = orderedModels.filter(
    (model) =>
      (effectiveFilter === "all" ||
        (effectiveFilter === "downloaded"
          ? downloaded.has(model.path)
          : !downloaded.has(model.path))) &&
      `${model.name} ${model.path}`
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
  );
  const install = async () => {
    if (!review || installing) return;
    setInstalling(true);
    try {
      await marketplaceApi.install(review);
      await onRefresh();
      setReview(null);
      onNotify("Download started.");
    } catch (error) {
      onNotify(String(error), true);
    } finally {
      setInstalling(false);
    }
  };
  return (
    <div className="workspace models-workspace">
      <aside
        id="models-sidebar"
        className={`workspace-sidebar${sidebarOpen ? "" : " is-collapsed"}`}
        aria-label="Models"
        aria-hidden={!sidebarOpen}
        inert={!sidebarOpen}
      >
        <h2>Models</h2>
        <h3>On this computer</h3>
        {orderedModels.map((model) => (
            <button
              key={model.id}
              aria-current={selectedId === model.id ? "page" : undefined}
              onClick={() => {
                onNavigate(model.id);
                onDetails(model);
              }}
            >
              <Icon name={model.isAuxiliary ? "plug" : "model"} />
              <span>{model.name}</span>
            </button>
        ))}
        {imageModels.map(model => <button type="button" key={model.id} onClick={() => setImageReview(model)}>
          <Icon name="image" /><span>{model.name}</span>
        </button>)}
        {!models.length && !imageModels.length && (
          <span className="workspace-empty">No models added.</span>
        )}
      </aside>
      <div className="workspace-scroll" data-workspace-scroll="models">
        <CatalogHeader title="Models" subtitle="Find and manage chat and image models" query={query} onQueryChange={setQuery} searchLabel="Search models" settingsLabel="Model folders and marketplaces" onSettings={()=>{setAddingMarketplace(false);setMarketplaces(true);}}>
          <CatalogAddMenu label="Add model or marketplace" items={[
            {id: "folder", label: choosingFolder ? "Select folders…" : "Model folder", icon: "folder", disabled: !native || foldersBusy || !!blockedReason, keepOpen: true, pending: choosingFolder,
              reason: !native ? "Open the desktop app to add model folders." : choosingFolder ? "Select folders in the system dialog." : blockedReason, onSelect: onAddFolders},
            {id: "marketplace", label: "Marketplace", icon: "globe", onSelect: () => {setAddingMarketplace(true);setMarketplaces(true);}},
          ]}/>
        </CatalogHeader>
        {!searching && <nav
          className="tabs"
          aria-label="Model filter"
          role="tablist"
        >
          {(
            [
              ["all", "All"],
              ["downloaded", "Downloaded"],
              ["imported", "Imported"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={filter === id}
              onClick={() => setFilter(id)}
            >
              {label}
            </button>
          ))}
        </nav>}
        {(local.length > 0 || effectiveFilter !== "all") && (
          <>
            <div className="catalog-section-heading">
              <h2>On this computer</h2>
              <span>{local.length} files</span>
            </div>
            <div className="unified-model-grid">
              {local.map((model) => {
                const profiles = settings.modelProfiles.filter(
                  (profile) => profile.modelPath === model.path,
                );
                return (
                  <article className="unified-model" key={model.id} role="button" tabIndex={0} aria-label={`Details for ${model.name}`}
                    onClick={()=>{onNavigate(model.id);onDetails(model);}}
                    onKeyDown={event=>{if(event.target===event.currentTarget && (event.key==="Enter"||event.key===" ")){event.preventDefault();onNavigate(model.id);onDetails(model);}}}>
                    <div className="unified-model-icon">
                      <Icon name={model.isAuxiliary ? "plug" : "model"} />
                    </div>
                    <div className="unified-model-copy">
                      <h3 className="unified-model-title">{model.name}</h3>
                      <p>
                        {model.quantization || "GGUF"} ·{" "}
                        {bytes(model.sizeBytes)}
                        {model.isAuxiliary ? " · Auxiliary" : ""}
                        {model.role === "embedding" ? " · Embedding model" : ""}
                      </p>
                      {model.error ? (
                        <p className="model-error">{model.error}</p>
                      ) : model.role === "embedding" ? (
                        <p className="form-help">Not available for generative chat profiles</p>
                      ) : !model.isAuxiliary && !profiles.length ? (
                        <p className="model-profile-hint">
                          <Icon name="info" />
                          <span>
                            No API profile.{" "}
                            <button
                              className="model-profile-create-link"
                              disabled={!!profileReason(model)}
                              onClick={event => {event.stopPropagation();onCreateProfile(model);}}
                            >
                              Create one
                            </button>{" "}
                            to use this model.
                          </span>
                        </p>
                      ) : null}
                    </div>
                    <div className="unified-model-actions">
                      <CatalogItemMenu label={`Options for ${model.name}`} items={[
                        ...(!model.isAuxiliary ? [{id:"profile",label:"Create API profile",icon:"plus" as const,disabled:!!profileReason(model),reason:profileReason(model),onSelect:()=>onCreateProfile(model)}] : []),
                        {id:"delete",label:"Delete model",icon:"trash",danger:true,disabled:!!deleteReason(model),reason:deleteReason(model),onSelect:()=>onDelete(model)},
                      ]}/>
                    </div>
                  </article>
                );
              })}
            </div>
            {!local.length && !(effectiveFilter === "downloaded" && imageModels.length) && <Empty icon="model" title="No matching models" />}
          </>
        )}
        {native && (effectiveFilter !== "imported" || imageReview) && (
          <InstalledImageModels query={query} installed={imageModels} review={imageReview} onReview={setImageReview}
            runtimeReady={imageRuntimeReady} onRefresh={onRefresh} onNotify={onNotify} />
        )}
        {imageDownloadRepo && <ImageDownloadDialog key={imageDownloadRepo} repo={imageDownloadRepo}
          installed={imageModels} runtimeReady={imageRuntimeReady} downloads={downloads}
          settings={settings} system={system} backends={imageBackends} gpuCount={imageGpuCount}
          downloadBlock={downloadError || (!downloadsReady ? "Wait for Downloads to finish loading." : undefined)}
          onClose={() => setImageDownloadRepo(null)} onRefresh={onRefresh} onNotify={onNotify} />}
        {effectiveFilter === "all" && (
          <>
            <div className="catalog-section-heading">
              <div className="models-discover-heading"><h2>Discover models</h2><p className="models-discover-status" role="status" aria-live="polite">
                {(loading || hubStatus.startsWith("Searching")) && <Spinner/>}
                {[loading ? "Searching marketplaces…" : entries.length ? `${entries.length} marketplace ${entries.length === 1 ? "model" : "models"}` : "", sourcesReady && hfEnabled && (!effectiveSource || effectiveSource === "huggingface") ? hubStatus : ""].filter(Boolean).join(" · ")}
              </p></div>
              {!searching && sources.length > 0 && (
                <Select
                  fitContent
                  className="models-source"
                  aria-label="Model source"
                  value={source}
                  onChange={(event) => setSource(event.target.value)}
                >
                  <option value="">All sources</option>
                  {hfEnabled && (
                    <option value="huggingface">Hugging Face</option>
                  )}
                  {sources.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.name}
                    </option>
                  ))}
                </Select>
              )}
            </div>
            {error && (
              <p className="form-help model-error" role="status">
                {error}
              </p>
            )}
            {sourcesReady && sourceOrder.filter(item => item.enabled && (!effectiveSource || item.id === effectiveSource)).map(item => item.id === "huggingface" ? (
              <Discover key={item.id}
                  localModels={models}
                  onOpenImageRepository={setImageDownloadRepo}
                  installedImageRepos={installedImageRepos}
                  embedded
                  onStatusChange={setHubStatus}
                  native={native}
                  settings={settings}
                  system={system}
                  runtimeReport={runtimeReport}
                  downloads={downloads}
                  downloadsReady={downloadsReady}
                  downloadError={downloadError}
                  query={query}
                  repositoryId={
                    selectedId?.startsWith("repo:") ? selectedId.slice(5) : null
                  }
                  onNavigateRepository={(id) =>
                    onNavigate(id ? `repo:${id}` : undefined)
                  }
                  onNotify={onNotify}
                  onRefresh={onRefresh}
                />
            ) : entries.some(entry => entry.sourceId === item.id) ? (
              <div className="unified-model-grid marketplace-models" key={item.id}>
                {entries.filter(entry => entry.sourceId === item.id).map((entry) => {
                  const open = () => entry.imageRepository ? setImageDownloadRepo(entry.imageRepository) : setReview(entry);
                  const availability = modelCatalogAvailability(
                    entry.review.sha256,
                    models,
                    downloads,
                  );
                  const isLocal = entry.imageRepository ? installedImageRepos.has(entry.imageRepository) : availability.blocked;
                  return (
                    <article
                      className="unified-model"
                      key={`${entry.sourceId}:${entry.id}`} role="button" tabIndex={0} aria-label={`View files for ${entry.name}`}
                      onClick={open} onKeyDown={event=>{if(event.target===event.currentTarget && (event.key==="Enter"||event.key===" ")){event.preventDefault();open();}}}
                    >
                      <div className="unified-model-icon">
                        {marketplaceIcon(entry.icon) ? (
                          <img src={marketplaceIcon(entry.icon)} alt="" />
                        ) : (
                          <Icon name={entry.imageRepository ? "image" : "model"} />
                        )}
                      </div>
                      <div className="unified-model-copy">
                        <h3 className="unified-model-title">{entry.name}</h3>
                        <p>{entry.description}</p>
                      </div>
                      {isLocal && <span className="unified-model-marker" title={entry.imageRepository ? "Downloaded" : availability.reason || availability.label}>{!entry.imageRepository && availability.label === "Downloading" ? <Spinner label="Downloading"/> : <Icon name="check"/>}</span>}
                    </article>
                  );
                })}
              </div>
            ) : null)}
            {Object.keys(more).length > 0 && (
              <div className="catalog-pagination">
                <Button
                  small
                  busy={loading}
                  onClick={() => {
                    const sourceId = sources.find(item => more[item.id])?.id;
                    if (!sourceId) return;
                    const cursor = more[sourceId];
                    const version = ++request.current;
                    setLoading(true);
                    void marketplaceApi
                      .entries("models", query, sourceId, cursor)
                      .then((page) => {
                        if (version === request.current) {
                          setEntries((items) => [
                            ...new Map(
                              [...items, ...page.entries].map((entry) => [
                                `${entry.sourceId}:${entry.id}`,
                                entry,
                              ]),
                            ).values(),
                          ]);
                          setMore((values) => {
                            const updated = { ...values };
                            if (page.nextCursor)
                              updated[sourceId] = page.nextCursor;
                            else delete updated[sourceId];
                            return updated;
                          });
                        }
                      })
                      .catch((error) => onNotify(String(error), true))
                      .finally(() => {
                        if (version === request.current) setLoading(false);
                      });
                  }}
                >
                  View more
                </Button>
              </div>
            )}
            {sourcesReady && !hfEnabled && !sources.length && (
              <Empty
                icon="globe"
                title="No enabled model marketplaces"
                action={
                  <Button
                    small
                    icon="globe"
                    onClick={() => {
                      setAddingMarketplace(false);
                      setMarketplaces(true);
                    }}
                  >
                    Manage marketplaces
                  </Button>
                }
              >
                Enable a source or add a custom marketplace.
              </Empty>
            )}

          </>
        )}
        <footer className="page-version" aria-label="App version">
          hStudio {appVersion}
        </footer>
      </div>
      {marketplaces && <CatalogSettings initialAdd={addingMarketplace} kind="models" native={native} onNotify={onNotify}
        onClose={()=>setMarketplaces(false)} onSourcesChanged={()=>setEpoch(value=>value+1)}
        folders={{paths:settings.modelDirectories,busy:foldersBusy,choosing:choosingFolder,blockedReason:!native?"Manage model folders in the desktop app":blockedReason,onAdd:onAddFolders,onRemove:onRemoveFolder}}/>}
      {review && (
        <Modal
          title={review.name}
          onClose={() => {
            if (!installing) setReview(null);
          }}
          footer={
            <>
              <Button disabled={installing} onClick={() => setReview(null)}>
                Cancel
              </Button>
              <Button
                icon="download"
                variant="primary"
                busy={installing}
                disabled={
                  !review.compatible ||
                  modelCatalogAvailability(
                    review.review.sha256,
                    models,
                    downloads,
                  ).blocked
                }
                disabledReason={
                  modelCatalogAvailability(
                    review.review.sha256,
                    models,
                    downloads,
                  ).reason || review.setupNotes
                }
                onClick={() => void install()}
              >
                {
                  modelCatalogAvailability(
                    review.review.sha256,
                    models,
                    downloads,
                  ).label
                }
              </Button>
            </>
          }
        >
          <p className="guard-description">{review.description}</p>
          <p className="form-help">{review.setupNotes}</p>
          {review.review.fileName != null && (
            <p className="form-help">{String(review.review.fileName)}</p>
          )}
        </Modal>
      )}
    </div>
  );
}
