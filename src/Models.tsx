import { configurationModel, imageDefault, modelDefault } from "./lib/modelConfigurations";
import type { ImageProfile } from "./lib/imageProfiles";
import type { RuntimeDeviceReport } from "./lib/runtimeDevices";
import { Tabs } from "./Tabs";
import { useEffect, useMemo, useRef, useState } from "react";
import { useAutomaticReadRetry } from "./lib/useAutomaticReadRetry";
import { modelCatalogAvailability } from "./lib/modelCatalog";
import { Discover } from "./Discover";
import { ImageDownloadDialog, InstalledImageModelDialog, imageModelDetails } from "./ImageModels";
import { hasConfiguredVision, imageModelCapabilities, localModelCapabilities, ModelCapabilityList, ModelSubtitle, ModelTitle, repositoryCapabilities } from "./ModelCapabilities";
import { CatalogAddMenu, CatalogHeader, CatalogItemMenu, CatalogSectionHeading } from "./CatalogControls";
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
  ImageCatalogEntry,
  ScannedModel,
  Settings,
  ModelProfile,
} from "./lib/types";
import { Icon } from "./icons";
import { Button, Empty, Modal, Select, bytes } from "./ui";
import { Spinner } from "./Spinner";
import "./models.css";

type ModelFilter = "all" | "downloaded" | "imported";
type LocalModel =
  | {kind: "text"; model: ScannedModel; marketplaceSourceId?: string | null}
  | {kind: "image"; model: ImageCatalogEntry; marketplaceSourceId: string};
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
  onModelSettings,
  onImageSettings,
  onEditVariant,
  onEditImageVariant,
  onCreateProfile,
  onCreateImageProfile,
  imageProfileReason,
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
  onModelSettings: (model: ScannedModel) => void;
  onImageSettings: (model: ImageCatalogEntry) => void;
  onEditVariant: (profile: ModelProfile) => void;
  onEditImageVariant: (profile: ImageProfile) => void;
  onCreateProfile: (model: ScannedModel) => void;
  onCreateImageProfile?: (model: ImageCatalogEntry) => void;
  imageProfileReason?: (model: ImageCatalogEntry) => string | undefined;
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
  const [imageReview, setImageReview] = useState<{id: string; deleting?: boolean} | null>(null);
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
  const installed: LocalModel[] = [
    ...models.map(model => ({kind: "text" as const, model, marketplaceSourceId: model.marketplaceSourceId})),
    ...imageModels.map(model => ({kind: "image" as const, model, marketplaceSourceId: "huggingface"})),
  ];
  const orderedModels = orderMarketplaceEntries(installed, sourceOrder);
  const term = query.trim().toLowerCase();
  const local = orderedModels.filter(entry => {
    const matches = entry.kind === "image"
      ? `${entry.model.name} ${entry.model.family} ${entry.model.repo} image generation ${entry.model.supportsEdit ? "image editing" : ""}`
      : `${entry.model.name} ${entry.model.path}`;
    const fromDownload = entry.kind === "image" || downloaded.has(entry.model.path);
    return (effectiveFilter === "all" || (effectiveFilter === "downloaded") === fromDownload)
      && matches.toLowerCase().includes(term);
  });
  const openModel = (entry: LocalModel) => {
    const primary = entry.kind === "image"
      ? imageDefault(settings.imageProfiles ?? [], entry.model.id)
      : modelDefault(settings.modelProfiles, entry.model.path, entry.model.defaultConfigurationId);
    // Auxiliary/unidentified files have information but no inference settings.
    if (!primary) {
      if (entry.kind === "text") onDetails(entry.model);
      else setImageReview({id: entry.model.id});
      return;
    }
    if (!native || blockedReason) return;
    if (entry.kind === "image") onImageSettings(entry.model);
    else onModelSettings(entry.model);
  };
  const textConfigurations = useMemo(() => {
    const grouped = new Map<string, ModelProfile[]>();
    for (const profile of settings.modelProfiles) {
      const model = configurationModel(profile, models);
      if (model) grouped.set(model.id, [...(grouped.get(model.id) ?? []), profile]);
    }
    return grouped;
  }, [settings.modelProfiles, models]);
  const imageConfigurations = useMemo(() => {
    const grouped = new Map<string, ImageProfile[]>();
    for (const profile of settings.imageProfiles ?? []) grouped.set(profile.imageModelId, [...(grouped.get(profile.imageModelId) ?? []), profile]);
    return grouped;
  }, [settings.imageProfiles]);
  const imageProfilesFor = (model: ImageCatalogEntry) => imageConfigurations.get(model.id) ?? [];
  const imageDeletionReason = (_model: ImageCatalogEntry) =>
    !native ? "Open the desktop app to delete models." : blockedReason || downloadError ||
    (!downloadsReady ? "Wait for Downloads to finish loading." : undefined);
  const reviewedImage = imageModels.find(model => model.id === imageReview?.id);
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
        className={`section-sidebar workspace-sidebar${sidebarOpen ? "" : " is-collapsed"}`}
        aria-label="Models"
        aria-hidden={!sidebarOpen}
        inert={!sidebarOpen}
      >
        <div className="section-sidebar-inner"><h2>Models</h2>
        <h3>On this computer</h3>
        {orderedModels.map(entry => (
            <button
              key={`${entry.kind}:${entry.model.id}`}
              aria-current={(entry.kind === "image" ? imageReview?.id : selectedId) === entry.model.id ? "page" : undefined}
              onClick={() => openModel(entry)}
            >
              <Icon name={entry.kind === "image" ? "image" : entry.model.isAuxiliary ? "plug" : "model"} />
              <span>{entry.kind === "image" ? imageDefault(settings.imageProfiles ?? [], entry.model.id)?.name || entry.model.name : modelDefault(settings.modelProfiles, entry.model.path, entry.model.defaultConfigurationId)?.name || entry.model.name}</span>
            </button>
        ))}
        {!models.length && !imageModels.length && (
          <span className="workspace-empty">No models added.</span>
        )}
        </div>
      </aside>
      <div className="workspace-scroll" data-workspace-scroll="models">
        <CatalogHeader title="Models" subtitle="Find and manage chat and image models" query={query} onQueryChange={setQuery} searchLabel="Search models" settingsLabel="Model folders and marketplaces" onSettings={()=>{setAddingMarketplace(false);setMarketplaces(true);}}>
          <CatalogAddMenu label="Add model or marketplace" items={[
            {id: "folder", label: choosingFolder ? "Select folders…" : "Model folder", icon: "folder", disabled: !native || foldersBusy || !!blockedReason, keepOpen: true, pending: choosingFolder,
              reason: !native ? "Open the desktop app to add model folders." : choosingFolder ? "Select folders in the system dialog." : blockedReason, onSelect: onAddFolders},
            {id: "marketplace", label: "Marketplace", icon: "globe", onSelect: () => {setAddingMarketplace(true);setMarketplaces(true);}},
          ]}/>
        </CatalogHeader>
        {!searching && <div className="catalog-filter-row"><Tabs
          as="nav"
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
        </Tabs></div>}
        {(local.length > 0 || effectiveFilter !== "all") && (
          <>
            <CatalogSectionHeading title="On this computer">
              <span>{local.length} {local.length === 1 ? "model" : "models"}</span>
            </CatalogSectionHeading>
            <div className="unified-model-grid">
              {local.map(entry => {
                const {model} = entry;
                const image = entry.kind === "image" ? entry.model : undefined;
                const text = entry.kind === "text" ? entry.model : undefined;
                const profiles = image ? imageProfilesFor(image)
                  : textConfigurations.get(text!.id) ?? [];
                const canHaveProfile = image ? true : !!text && !text.isAuxiliary && text.role !== "embedding" && text.role !== "unknown" && text.tensorInfoComplete !== false && text.tensorCount !== 0;
                const createReason = image
                  ? image.repairNeeded ? "Download this model again before changing its settings."
                    : imageProfileReason?.(image) || (!onCreateImageProfile ? "Model settings are still being prepared." : undefined)
                  : text ? profileReason(text) : undefined;
                const removalReason = image ? imageDeletionReason(image) : text ? deleteReason(text) : undefined;
                const primary = image ? imageDefault(settings.imageProfiles ?? [], image.id) : text ? modelDefault(settings.modelProfiles, text.path, text.defaultConfigurationId) : undefined;
                const variants = profiles.filter(profile => !profile.isDefault);
                const settingsReason = !canHaveProfile ? "This file is not available for inference settings."
                  : createReason || (!primary ? "Preparing model settings…" : undefined);
                const openReason = !native ? "Open the desktop app to edit model settings." : blockedReason || (!primary ? "Preparing model settings…" : undefined);
                const openSettings = () => {
                  if (openReason) return;
                  if (image) onImageSettings(image);
                  else if (text) onModelSettings(text);
                };
                const create = () => {
                  if (image) onCreateImageProfile?.(image);
                  else if (text) onCreateProfile(text);
                };
                const remove = () => {
                  if (image) setImageReview({id: image.id, deleting: true});
                  else if (text) onDelete(text);
                };
                const features = entry.kind === "image" ? imageModelCapabilities(entry.model.supportsEdit)
                  : localModelCapabilities(entry.model, hasConfiguredVision(entry.model.path, textConfigurations.get(entry.model.id) ?? [], models));
                const metadata = image ? imageModelDetails(image) : [
                  text?.quantization || "GGUF", bytes(model.sizeBytes), text?.architecture,
                  text?.isAuxiliary ? "Auxiliary" : null,
                ].filter(Boolean).join(" · ");
                return (
                  <article className="surface-card catalog-entry unified-model" key={`${entry.kind}:${model.id}`} role="button" tabIndex={0} aria-label={`Settings for ${primary?.name || model.name}`}
                    onClick={() => openModel(entry)}
                    onKeyDown={event => {
                      if (event.target !== event.currentTarget || (event.key !== "Enter" && event.key !== " ")) return;
                      event.preventDefault();
                      openModel(entry);
                    }}>
                    <div className="unified-model-icon">
                      <Icon name={image ? "image" : text?.isAuxiliary ? "plug" : "model"} />
                    </div>
                    <div className="unified-model-copy">
                      <ModelTitle capabilities={features}>{primary?.name || model.name}</ModelTitle>
                      <p><ModelSubtitle detail={metadata} /></p>
                      {image?.repairNeeded ? (
                        <p className="model-error">Needs a new download</p>
                      ) : text?.error || text?.compatibilityError ? (
                        <p className="model-error">{text.error || text.compatibilityError}</p>
                      ) : text?.role === "embedding" ? (
                        <p className="form-help">Not available for chat generation</p>
                      ) : text?.role === "unknown" ? (
                        <p className="form-help">Model layout could not be identified</p>
                      ) : text?.tensorInfoComplete === false || text?.tensorCount === 0 ? (
                        <p className="form-help">Model metadata is incomplete</p>
                      ) : canHaveProfile && !primary ? (
                        <p className="form-help">Preparing model settings…</p>
                      ) : null}
                    </div>
                    <div className="unified-model-actions catalog-entry-action">
                      <CatalogItemMenu label={`Options for ${model.name}`} items={[
                        ...(primary ? [{id:"settings",label:"Model settings",icon:"settings" as const,disabled:!!openReason,reason:openReason,onSelect:openSettings}] : []),
                        ...(canHaveProfile || variants.length > 0 ? [{id:"variants",label:"Variants",icon:"apiProfile" as const,items:[
                          ...variants.map(variant => ({id:`variant:${variant.id}`,label:variant.name,icon:"settings" as const,
                            disabled:!native || !!blockedReason,reason:!native ? "Open the desktop app to edit model settings." : blockedReason,onSelect:() => {
                              if (image) onEditImageVariant(variant as ImageProfile);
                              else onEditVariant(variant as ModelProfile);
                            }})),
                          {id:"create-variant",label:"Create variant",icon:"plus" as const,separatorBefore:variants.length > 0,
                            disabled:!!settingsReason,reason:settingsReason,onSelect:create},
                        ]}] : []),
                        {id:"delete",label:"Delete model",icon:"trash",danger:true,disabled:!!removalReason,reason:removalReason,onSelect:remove},
                      ]}/>
                    </div>
                  </article>
                );
              })}
            </div>
            {!local.length && <Empty icon="model" title="No matching models" />}
          </>
        )}
        {reviewedImage && <InstalledImageModelDialog
          key={`${reviewedImage.id}:${imageReview?.deleting || false}`} model={reviewedImage} initiallyDeleting={imageReview?.deleting}
          profiles={settings.imageProfiles ?? []} deleteReason={imageDeletionReason(reviewedImage)}
          onClose={() => setImageReview(null)} runtimeReady={imageRuntimeReady} onRefresh={onRefresh} onNotify={onNotify} />}
        {imageDownloadRepo && <ImageDownloadDialog key={imageDownloadRepo} repo={imageDownloadRepo}
          installed={imageModels} runtimeReady={imageRuntimeReady} downloads={downloads}
          settings={settings} system={system} backends={imageBackends} gpuCount={imageGpuCount}
          downloadBlock={downloadError || (!downloadsReady ? "Wait for Downloads to finish loading." : undefined)}
          onClose={() => setImageDownloadRepo(null)} onRefresh={onRefresh} onNotify={onNotify} />}
        {effectiveFilter === "all" && (
          <>
            <CatalogSectionHeading title="Discover models" description={<>
                {(loading || hubStatus.startsWith("Searching")) && <Spinner/>}
                {[loading ? "Searching marketplaces…" : entries.length ? `${entries.length} marketplace ${entries.length === 1 ? "model" : "models"}` : "", sourcesReady && hfEnabled && (!effectiveSource || effectiveSource === "huggingface") ? hubStatus : ""].filter(Boolean).join(" · ")}
              </>}>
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
            </CatalogSectionHeading>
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
                      className="surface-card catalog-entry unified-model"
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
                        <ModelTitle capabilities={repositoryCapabilities({kind: entry.imageRepository ? "image" : "text", tags: []})}>{entry.name}</ModelTitle>
                        <p><ModelSubtitle detail={entry.description} /></p>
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
          headerDetails={<ModelCapabilityList capabilities={repositoryCapabilities({kind: review.imageRepository ? "image" : "text", tags: []})} labels />}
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
