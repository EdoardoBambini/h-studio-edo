import { memoryConfiguration } from "./lib/memoryConfiguration";
import { AUTO_CONTEXT } from "./lib/modelContext";
import type { RuntimeDeviceReport } from "./lib/runtimeDevices";
import { Spinner } from "./Spinner";
import { useEffect, useMemo, useRef, useState } from "react";
import { useAutomaticReadRetry } from "./lib/useAutomaticReadRetry";
import { api } from "./lib/bridge";
import type {
  AppSnapshot,
  AuxiliaryChoice,
  DownloadJob,
  HubFile,
  HubModel,
  ModelAuxiliaries,
  ModelHeaderInspection,
  Settings,
  ScannedModel,
} from "./lib/types";
import {
  LatestRequest,
  mergeRepositories,
  modelFit,
  quantization,
  downloadAvailability,
  applyModelInspection,
} from "./lib/discovery";
import { Icon } from "./icons";
import { Disclosure } from "./Disclosure";
import {
  Badge,
  Button,
  Empty,
  Modal,
  Notice,
  PageHeading,
  Panel,
  Select,
  Switch,
  Tooltip,
  bytes,
  number,
} from "./ui";
import "./discover.css";

interface DiscoverProps {
  native: boolean;
  embedded?: boolean;
  onStatusChange?: (status: string) => void;
  localModels?: ScannedModel[];
  query?: string;
  onQueryChange?: (query: string) => void;
  repositoryId?: string | null;
  onNavigateRepository?: (id: string | null) => void;
  onOpenImageRepository?: (repo: string) => void;
  installedImageRepos?: ReadonlySet<string>;
  settings: Settings;
  system: AppSnapshot["system"] | null;
  runtimeReport?: RuntimeDeviceReport | null;
  downloads: DownloadJob[];
  downloadsReady?: boolean;
  downloadError?: string | null;
  onNotify: (message: string, error?: boolean) => void;
  onRefresh: () => Promise<void>;
}
function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function useHubSearch(query: string, scope: "chat" | "image", enabled: boolean) {
  const [models, setModels] = useState<HubModel[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [searchLoading, setSearchLoading] = useState(false);
  const [moreLoading, setMoreLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const request = useRef(new LatestRequest());
  const signalRef = useRef<AbortSignal | null>(null);
  const inFlight = useRef(false);

  const fetchPage = async (signal: AbortSignal, next: string | null) => {
    if (signal.aborted || inFlight.current) return;
    inFlight.current = true;
    setError(null);
    if (next) setMoreLoading(true);
    else setSearchLoading(true);
    try {
      const page = await api.searchModels(query, next, scope);
      if (signal.aborted) return;
      setModels(previous => next ? mergeRepositories(previous, page.models) : page.models);
      setCursor(page.nextCursor === next ? null : page.nextCursor);
    } catch (failure) {
      if (!signal.aborted) setError(errorMessage(failure));
    } finally {
      if (!signal.aborted) {
        inFlight.current = false;
        setSearchLoading(false);
        setMoreLoading(false);
      }
    }
  };

  useEffect(() => {
    if (!enabled) return;
    const signal = request.current.begin();
    signalRef.current = signal;
    inFlight.current = false;
    setSearchLoading(true);
    setMoreLoading(false);
    setError(null);
    setCursor(null);
    setModels([]);
    const timer = window.setTimeout(() => void fetchPage(signal, null), 300);
    return () => {
      window.clearTimeout(timer);
      request.current.cancel();
    };
  }, [query, scope, enabled]);

  const loadMore = () => {
    if (signalRef.current && cursor) return fetchPage(signalRef.current, cursor);
  };
  useAutomaticReadRetry({enabled, identity: query, error, pending: searchLoading || moreLoading,
    retry: () => { if (signalRef.current) return fetchPage(signalRef.current, cursor); }});
  return {models, cursor, searchLoading, moreLoading, error, loadMore};
}

function downloadable(file: HubFile) {
  return !file.unsupportedReason && !!file.sha256;
}
function inspectionKey(repo: string, file: HubFile) {
  return `${repo}@${file.revision}/${file.name}`;
}
function memoryBytes(value: number | null) {
  return value === null ? "Unknown" : `${(value / 1024 ** 3).toFixed(2)} GiB`;
}

const auxiliaryLabels: Record<AuxiliaryChoice["kind"], string> = {
  vision: "Vision projector",
  "draft-mtp": "MTP",
  "draft-dflash": "DFlash",
  "draft-eagle3": "EAGLE3",
  "draft-dspark": "DSpark",
  "draft-simple": "Draft model",
};

function auxiliarySize(choice: AuxiliaryChoice) {
  return choice.embedded ? "Included in the model"
    : choice.localPath ? "On disk" : `+${bytes(choice.sizeBytes)}`;
}

function DownloadAuxiliary({
  label,
  description,
  choiceLabel,
  enabled,
  onToggle,
  group,
  selection,
  onSelect,
  disabled,
}: {
  label: string;
  description: string;
  choiceLabel: string;
  enabled: boolean;
  onToggle: () => void;
  group: ModelAuxiliaries["vision"];
  selection: AuxiliaryChoice | undefined;
  onSelect: (id: string) => void;
  disabled: boolean;
}) {
  if (!group.candidates.length) return null;
  const detail = selection && enabled
    ? `${auxiliaryLabels[selection.kind]} · ${auxiliarySize(selection)}`
    : description;
  return (
    <div className="model-download-auxiliary">
      <div className="model-download-auxiliary-row">
        <div>
          <h3>{label}</h3>
          <p className="form-help">{detail}</p>
        </div>
        <Switch label={label} checked={enabled} onChange={onToggle} disabled={disabled} />
      </div>
      {enabled && (group.candidates.length > 1 || !selection) && (
        <Select
          aria-label={choiceLabel}
          disabled={disabled}
          value={selection?.id ?? ""}
          onChange={({target}) => onSelect(target.value)}
          optionDescriptions={Object.fromEntries(group.candidates.map(choice => [
            choice.id,
            [choice.id === group.recommended ? "Recommended" : "", auxiliarySize(choice)].filter(Boolean).join(" · "),
          ]))}
        >
          <option value="" disabled hidden>{choiceLabel}</option>
          {group.candidates.map(choice => (
            <option key={choice.id} value={choice.id}>
              {choice.kind === "vision" ? choice.id : choice.embedded ? choice.name : `${auxiliaryLabels[choice.kind]} · ${choice.id}`}
            </option>
          ))}
        </Select>
      )}
    </div>
  );
}

type AuxiliarySelection = {
  visionEnabled?: boolean;
  visionId?: string;
  accelerationEnabled?: boolean;
  accelerationId?: string;
};

export function Discover({
  native,
  embedded = false,
  onStatusChange,
  localModels,
  query: controlledQuery,
  onQueryChange,
  repositoryId,
  onNavigateRepository,
  onOpenImageRepository,
  installedImageRepos,
  settings,
  system,
  runtimeReport = null,
  downloads,
  downloadsReady = true,
  downloadError = null,
  onNotify,
  onRefresh,
}: DiscoverProps) {
  const [localQuery, setLocalQuery] = useState("");
  const query = controlledQuery ?? localQuery;
  const setQuery = (value:string) => { setLocalQuery(value); onQueryChange?.(value); };
  const term = query.trim();
  const chatSearch = useHubSearch(term, "chat", native);
  const imageSearch = useHubSearch(term, "image", native);
  const models = useMemo(() => mergeRepositories(imageSearch.models, chatSearch.models)
    .sort((left, right) => right.downloads - left.downloads), [imageSearch.models, chatSearch.models]);
  const hasMore = !!(chatSearch.cursor || imageSearch.cursor);
  const searchLoading = chatSearch.searchLoading || imageSearch.searchLoading;
  const moreLoading = chatSearch.moreLoading || imageSearch.moreLoading;
  const searchErrors = [chatSearch.error, imageSearch.error];
  const searchError = chatSearch.error && chatSearch.error === imageSearch.error ? chatSearch.error
    : searchErrors.flatMap((error, index) => error ? [`${index ? "Image models" : "GGUF models"}: ${error}`] : []).join(" · ");
  const searchStatus = searchLoading ? "Searching Hugging Face…" : `${number(models.length)} ${models.length === 1 ? "repository" : "repositories"}${term ? ` for “${term}”` : ""} · Sorted by downloads`;
  useEffect(()=>{onStatusChange?.(searchStatus);},[onStatusChange,searchStatus]);
  const [repository, setRepository] = useState<HubModel | null>(null);
  const [repoLoading, setRepoLoading] = useState(false);
  const [files, setFiles] = useState<HubFile[] | null>(null);
  const [repoError, setRepoError] = useState<string | null>(null);
  const [selectedFile, setSelectedFile] = useState("");
  // Auto only resolves at load time. Use a concrete comparison in the Store.
  const defaultEstimateContext = settings.contextSize === AUTO_CONTEXT ? 8192 : settings.contextSize;
  const [estimateContext, setEstimateContext] = useState(defaultEstimateContext);
  const [inspected, setInspected] = useState<
    Record<string, ModelHeaderInspection>
  >({});
  const inspectionCache = useRef<Record<string, ModelHeaderInspection>>({});
  const [inspecting, setInspecting] = useState<Set<string>>(new Set());
  const [inspectionErrors, setInspectionErrors] = useState<
    Record<string, string>
  >({});
  const [inspectionAttempt, setInspectionAttempt] = useState(0);
  const inspectionRequest = useRef(new LatestRequest());
  const repoRequest = useRef(new LatestRequest());
  const repoSignal = useRef<AbortSignal | null>(null);
  const [pending, setPending] = useState<Set<string>>(new Set());
  const pendingRef = useRef(new Set<string>());
  const [auxiliaryState, setAuxiliaryState] = useState<{
    key: string;
    plan: ModelAuxiliaries | null;
    error: string | null;
  } | null>(null);
  const [auxiliarySelections, setAuxiliarySelections] = useState<Record<string, AuxiliarySelection>>({});
  const queueBlockReason = downloadError
    ? "Downloads are unavailable until their saved history can be loaded."
    : !downloadsReady
      ? "Wait for the saved download queue to finish loading."
      : undefined;
  const visibleFiles = useMemo(() => files?.map(file => applyModelInspection(file,
    repository ? inspected[inspectionKey(repository.id, file)] : null)), [files, repository, inspected]);
  const selected = visibleFiles?.find((file) => file.name === selectedFile);
  const selectedKey =
    repository && selected ? inspectionKey(repository.id, selected) : null;
  const selectedMetadata = selectedKey ? inspected[selectedKey] || null : null;
  const inspectionError = selectedKey
    ? inspectionErrors[selectedKey] || null
    : null;
  const fitConfiguration = useMemo(() => memoryConfiguration(settings, null, runtimeReport, system), [settings, runtimeReport, system]);
  const auxiliaryRepo = repository?.id;
  const auxiliaryFile = selected?.name;
  const auxiliaryRevision = selected?.revision;
  const useImageDownload = selected?.formatRole === "image";
  const architectureBlock = settings.runnerPath ? null : selected?.architectureError;
  const showTextEstimate = !!selected && !useImageDownload &&
    !selected.architectureError && !selected.isAuxiliary &&
    !selected.unsupportedReason && selected.role !== "embedding";
  const canPlanAuxiliaries = !!selectedKey && !!selected && downloadable(selected) &&
    showTextEstimate && selected.localMatch !== "destination-conflict";
  const currentAuxiliaryState = selectedKey === auxiliaryState?.key ? auxiliaryState : null;
  const auxiliaryPlan = canPlanAuxiliaries ? currentAuxiliaryState?.plan : null;
  const checkingAuxiliaries = canPlanAuxiliaries && !currentAuxiliaryState;
  const options = (selectedKey && auxiliarySelections[selectedKey]) || {};
  const selectAuxiliary = (patch: AuxiliarySelection) => {
    if (selectedKey) setAuxiliarySelections(previous => ({
      ...previous, [selectedKey]: {...previous[selectedKey], ...patch},
    }));
  };
  const includeVision = !!auxiliaryPlan && (options.visionEnabled ?? !!auxiliaryPlan.vision.recommended);
  const includeAcceleration = !!auxiliaryPlan && (options.accelerationEnabled ?? false);
  const visionId = options.visionId ?? auxiliaryPlan?.vision.recommended;
  const accelerationId = options.accelerationId ?? auxiliaryPlan?.acceleration.recommended;
  const visionChoice = auxiliaryPlan?.vision.candidates.find(choice => choice.id === visionId);
  const accelerationChoice = auxiliaryPlan?.acceleration.candidates.find(choice => choice.id === accelerationId);
  const vision = includeVision ? visionChoice : undefined;
  const acceleration = includeAcceleration ? accelerationChoice : undefined;
  const unresolvedChoice = (includeVision && !vision) || (includeAcceleration && !acceleration);
  const primaryAvailability = repository && selected
    ? downloadAvailability(repository.id, selected, downloads) : null;
  const primaryAvailableLocally = !!selected?.localPath && selected.localMatch !== "destination-conflict";
  const canAddAuxiliary = primaryAvailableLocally && !!(vision || acceleration);
  const downloadBlockReason = queueBlockReason ||
    (!selected ? "Select a file first" : selected.unsupportedReason || architectureBlock ||
      (useImageDownload ? "Use the image download options for this file." : undefined) ||
      (!selected.sha256 ? "A published SHA-256 is required" : undefined)) ||
    (selectedKey && !selectedMetadata && !inspectionError ? "Checking the GGUF header." : undefined) ||
    (checkingAuxiliaries ? "Checking optional files." : undefined) ||
    (unresolvedChoice ? "Choose a file for each enabled option." : undefined) ||
    (primaryAvailability?.blocked && !canAddAuxiliary ? primaryAvailability.reason : undefined);
  const additionalDownloadBytes = [vision, acceleration].reduce(
    (total, choice) => total + (choice && !choice.embedded && !choice.localPath ? choice.sizeBytes : 0),
    0,
  );
  const plannedDownloadBytes = primaryAvailableLocally
    ? additionalDownloadBytes : (selected?.sizeBytes ?? 0) + additionalDownloadBytes;
  const selectedFit = useMemo(
    () =>
      selected
        ? modelFit(
            selected,
            fitConfiguration.hardware,
            estimateContext,
            settings.gpuLayers,
            selectedMetadata,
            fitConfiguration.options,
          )
        : null,
    [selected, fitConfiguration, estimateContext, settings.gpuLayers, selectedMetadata],
  );
  useEffect(
    () => setEstimateContext(defaultEstimateContext),
    [defaultEstimateContext],
  );

  useEffect(
    () => () => {
      repoRequest.current.cancel();
      inspectionRequest.current.cancel();
    },
    [],
  );

  const selectFile = (name: string) => setSelectedFile(name);
  useEffect(() => {
    if (!native || !repository || !files) return;
    const signal = inspectionRequest.current.begin();
    const queue = files
      .filter(
        (file) =>
          (!file.unsupportedReason || !!file.compatibilityError) &&
          !inspectionCache.current[inspectionKey(repository.id, file)],
      )
      .sort(
        (a, b) =>
          Number(/Q4_K_M/i.test(b.name)) - Number(/Q4_K_M/i.test(a.name)),
      );
    setInspectionErrors({});
    setInspecting(new Set());
    const worker = async () => {
      while (!signal.aborted) {
        const file = queue.shift();
        if (!file) return;
        const key = inspectionKey(repository.id, file);
        setInspecting((previous) => new Set([...previous, key]));
        try {
          const metadata = await api.inspectRepositoryFile(
            repository.id,
            file.name,
            file.revision,
          );
          if (!signal.aborted) {
            inspectionCache.current[key] = metadata;
            setInspected((previous) => ({ ...previous, [key]: metadata }));
          }
        } catch (error) {
          if (!signal.aborted)
            setInspectionErrors((previous) => ({
              ...previous,
              [key]: errorMessage(error),
            }));
        } finally {
          if (!signal.aborted)
            setInspecting((previous) => {
              const next = new Set(previous);
              next.delete(key);
              return next;
            });
        }
      }
    };
    void Promise.all([worker(), worker()]);
    return () => inspectionRequest.current.cancel();
  }, [native, repository, files, inspectionAttempt]);

  const openRepository = (model: HubModel, fromNavigation = false) => {
    if (!fromNavigation) onNavigateRepository?.(model.id);
    const signal = repoRequest.current.begin();
    repoSignal.current = signal;
    setRepository(model);
    setRepoLoading(true);
    setFiles(null);
    setRepoError(null);
    setAuxiliaryState(null);
    setAuxiliarySelections({});
    selectFile("");
    void api
      .listRepositoryFiles(model.id)
      .then((result) => {
        if (signal.aborted) return;
        setFiles(result);
        const preferred = result.find(
          (file) =>
            downloadable(file) &&
            !file.isAuxiliary &&
            /Q4_K_M/i.test(file.name),
        );
        setSelectedFile(
          preferred?.name || result.find(file => downloadable(file) && !file.isAuxiliary)?.name ||
          result.find(downloadable)?.name || "",
        );
      })
      .catch((error) => {
        if (!signal.aborted) setRepoError(errorMessage(error));
      }).finally(() => { if (!signal.aborted) setRepoLoading(false); });
  };

  useAutomaticReadRetry({enabled: native && !!repository, identity: repository?.id || "", error: repoError, pending: repoLoading,
    retry: () => {if (repository) openRepository(repository, true);}});
  useAutomaticReadRetry({enabled: native && !!selectedKey, identity: selectedKey || "", error: inspectionError, pending: !!selectedKey && inspecting.has(selectedKey),
    retry: () => {setInspectionAttempt(value => value + 1);}});
  const closeRepository = (fromNavigation = false) => {
    if (!fromNavigation) onNavigateRepository?.(null);
    repoRequest.current.cancel();
    inspectionRequest.current.cancel();
    setInspecting(new Set());
    setInspectionErrors({});
    setRepository(null);
  };
  useEffect(() => {
    if (repositoryId === undefined) return;
    if (repositoryId && repositoryId !== repository?.id) openRepository(models.find(model => model.id === repositoryId) || {id:repositoryId,downloads:0,likes:0,lastModified:null,tags:[]}, true);
    else if (!repositoryId && repository) closeRepository(true);
  }, [repositoryId]);
  const runOperation = async (
    key: string,
    operation: () => Promise<unknown>,
    message: string,
  ) => {
    if (pendingRef.current.has(key)) return;
    pendingRef.current.add(key);
    setPending(new Set(pendingRef.current));
    try {
      await operation();
      onNotify(message);
    } catch (error) {
      onNotify(errorMessage(error), true);
    } finally {
      await onRefresh().catch(() => {});
      pendingRef.current.delete(key);
      setPending(new Set(pendingRef.current));
    }
  };
  const completedDownloads = downloads
    .filter((job) => job.state === "completed")
    .map((job) => job.id)
    .sort()
    .join("|");
  useEffect(() => {
    if (!native || !canPlanAuxiliaries || !auxiliaryRepo || !auxiliaryFile || !auxiliaryRevision || !selectedKey) return;
    let cancelled = false;
    void api.modelAuxiliaries(auxiliaryRepo, auxiliaryFile, auxiliaryRevision).then(plan => {
      if (!cancelled) setAuxiliaryState({key: selectedKey, plan, error: null});
    }).catch(error => {
      if (!cancelled) setAuxiliaryState({key: selectedKey, plan: null, error: errorMessage(error)});
    });
    return () => { cancelled = true; };
  }, [native, canPlanAuxiliaries, auxiliaryRepo, auxiliaryFile, auxiliaryRevision, selectedKey, completedDownloads]);
  useEffect(() => {
    if (!native || !repository || !files) return;
    const signal = repoSignal.current;
    let cancelled = false;
    void api
      .listRepositoryFiles(repository.id)
      .then((result) => {
        if (!cancelled && signal && !signal.aborted) setFiles(result);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
    // Refresh presence after a completed download, not on every telemetry tick.
  }, [native, repository, completedDownloads]);
  const startSelected = () => {
    if (!repository || !selected || downloadBlockReason) return;
    const repo = repository.id;
    const file = selected;
    const signal = repoSignal.current;
    void runOperation(
      "start",
      async () => {
        if (canPlanAuxiliaries && auxiliaryPlan) {
          await api.startModelDownload(repo, file.name, file.revision, vision?.id ?? null, acceleration?.id ?? null);
        } else {
          await api.startDownload(repo, file.name, file.revision);
        }
        if (signal && !signal.aborted) closeRepository();
      },
      canAddAuxiliary && !additionalDownloadBytes ? "Model files linked" : "Download started",
    );
  };

  return (
    <>
      {!embedded && <><PageHeading
        title="Models"
        description="Search for GGUF and image models on Hugging Face"
      />
      <div className="discover-search live-search">
        <div className="search-field">
          <Icon name="search" />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search model family, publisher or owner/repository…"
            aria-label="Search Hugging Face models"
            maxLength={200} autoCorrect="off" autoCapitalize="none" spellCheck={false} autoComplete="off"
            disabled={!native}
          />
          {searchLoading && <Spinner label="Searching" />}
          {query && (
            <button
              className="icon-button"
              aria-label="Clear search"
              onClick={() => setQuery("")}
            >
              <Icon name="close" />
            </button>
          )}
        </div>
      </div>
      </>}
      <div className="catalog-results" aria-busy={searchLoading}>
        {!native ? (
          <Panel>
            <Empty icon="compass" title="Desktop app required">
              Model search and downloads are available in the desktop app.
            </Empty>
          </Panel>
        ) : (
          <>
            {!embedded && <div className="catalog-result-status" role="status" aria-live="polite">{searchStatus}</div>}
            {searchError && (
              <Notice tone="warning" icon="alert">
                {searchError}

              </Notice>
            )}
            {models.length > 0 ? (
              <>
                <div className="discover-grid">
                  {models.map((model) => {
                    const imageModel = model.kind === "image";
                    const open = () => imageModel && onOpenImageRepository ? onOpenImageRepository(model.id) : openRepository(model);
                    const present = imageModel ? installedImageRepos?.has(model.id) : downloads.some(job=>job.repo===model.id&&job.state==="completed"&&(!localModels||localModels.some(local=>local.path===job.path||!!local.downloadSha256&&local.downloadSha256===job.sha256)));
                    return <article className="catalog-card model-repository-row" key={model.id} role="button" tabIndex={0} aria-label={`View files for ${model.id}`}
                      onClick={open} onKeyDown={event=>{if(event.target===event.currentTarget && (event.key==="Enter"||event.key===" ")){event.preventDefault();open();}}}>
                      <div className="unified-model-icon"><Icon name={imageModel ? "image" : "model"}/></div>
                      <div className="unified-model-copy"><h3 className="unified-model-title">{model.id.split("/").slice(1).join("/")||model.id}</h3>
                        <p>{model.id.split("/")[0]} · {number(model.downloads)} downloads{imageModel ? " · Image model" : ""}{model.tags.find(tag=>tag.startsWith("license:")) ? ` · ${model.tags.find(tag=>tag.startsWith("license:"))!.replace("license:","")}` : ""}</p>
                      </div>
                      {present&&<span className="unified-model-marker" title="Downloaded"><Icon name="check"/></span>}
                    </article>;
                  })}
                </div>
                <div className="catalog-pagination">
                  {hasMore ? (
                    <Button
                      icon="plus"
                      busy={moreLoading}
                      onClick={() => { void chatSearch.loadMore(); void imageSearch.loadMore(); }}
                    >
                      Load more repositories
                    </Button>
                  ) : !searchLoading && !searchError && (
                    <p className="form-help">End of results</p>
                  )}
                </div>
              </>
            ) : !searchLoading && !searchError ? (
              <Panel>
                <Empty icon="search" title="No model repositories found">
                  Try a model family, publisher or repository name.
                </Empty>
              </Panel>
            ) : searchLoading ? (
              <Panel>
                <Empty icon="search" title="Searching…">
                  <Spinner />
                </Empty>
              </Panel>
            ) : null}
          </>
        )}
      </div>
      {repository && (
        <Modal
          title={repository.id}
          description="Choose a model and optional files to download."
          onClose={() => closeRepository()}
          footer={
            <>
              <Button onClick={closeRepository}>Close</Button>
              {useImageDownload && onOpenImageRepository ? <Button
                variant="primary"
                icon="image"
                onClick={() => {
                  closeRepository();
                  onOpenImageRepository(repository.id);
                }}
              >Open image download</Button> : <Button
                variant="primary"
                icon="download"
                busy={pending.has("start")}
                disabled={!!downloadBlockReason}
                title={downloadBlockReason || undefined}
                onClick={startSelected}
              >
                {canAddAuxiliary ? additionalDownloadBytes ? "Download auxiliaries" : "Use selected auxiliaries"
                  : primaryAvailability?.label || (selected?.isAuxiliary ? "Download file" : "Download model")}
              </Button>}
            </>
          }
        >
          {repoError ? (
            <Notice tone="warning" icon="alert">
              {repoError}

            </Notice>
          ) : files === null ? (
            <Empty icon="download" title="Reading the repository…">
              <Spinner />
            </Empty>
          ) : files.length ? (
            <>
              <p className="section-caption">
                File sizes are disk sizes. Memory guidance updates automatically
                as each header is read. Initial badges
                check weights only; context, recurrent state and runtime buffers
                are included after inspection.
              </p>
              <div className="file-options">
                {visibleFiles?.map((file) => {
                  const key = inspectionKey(repository.id, file);
                  const fit = modelFit(
                    file,
                    fitConfiguration.hardware,
                    estimateContext,
                    settings.gpuLayers,
                    inspected[key] || null,
                    fitConfiguration.options,
                  );
                  const availability = downloadAvailability(
                    repository.id,
                    file,
                    downloads,
                  );
                  const quant = quantization(file.name);
                  const headerUnavailable = !!inspectionErrors[key];
                  const fitLabel = headerUnavailable
                    ? fit.label.replace("checking context", "header unavailable")
                    : fit.label;
                  const unavailable =
                    file.unsupportedReason ||
                    (!file.sha256
                      ? "The publisher has not provided a SHA-256"
                      : null);
                  return (
                    <label
                      key={file.name}
                      className={`file-option discovery-file ${
                        selectedFile === file.name ? "selected" : ""
                      } ${unavailable ? "unavailable" : ""}`}
                    >
                      <input
                        type="radio"
                        name="gguf-file"
                        value={file.name}
                        checked={selectedFile === file.name}
                        onChange={() => selectFile(file.name)}
                        disabled={!downloadable(file)}
                      />
                      <div className="file-copy">
                        <strong>{file.name}</strong>
                        <p>
                          Disk: {bytes(file.sizeBytes)}
                          {file.splitCount ? ` · ${file.splitCount} files` : ""}
                          {quant ? ` · ${quant}` : ""}
                          {unavailable ? ` · ${unavailable}` : ""}
                        </p>
                        {availability.label && (
                          <Tooltip
                            content={availability.reason || ""}
                            className="download-presence"
                            focusable
                          >
                            <Badge
                              tone={
                                file.localMatch === "destination-conflict"
                                  ? "warning"
                                  : file.localPath
                                    ? "success"
                                    : "neutral"
                              }
                            >
                              {availability.label}
                            </Badge>
                          </Tooltip>
                        )}
                        <Tooltip
                          content={unavailable || (headerUnavailable ? `Header unavailable. ${fit.reason}` : fit.reason)}
                          focusable
                          className="fit-explanation-trigger"
                        >
                          <Badge tone={fit.tone}>{fitLabel}</Badge>
                        </Tooltip>
                      </div>
                    </label>
                  );
                })}
              </div>
              {checkingAuxiliaries && <p className="header-inspection-status model-download-auxiliary-status" role="status">
                <Spinner /> Checking optional files…
              </p>}
              {canPlanAuxiliaries && currentAuxiliaryState?.error && (
                <p className="form-help model-download-auxiliary-status" role="status">
                  Could not check optional files. {currentAuxiliaryState.error}
                </p>
              )}
              {auxiliaryPlan && !!(auxiliaryPlan.vision.candidates.length || auxiliaryPlan.acceleration.candidates.length) && (
                <section className="model-download-auxiliaries" aria-label="Optional model files">
                  <DownloadAuxiliary
                    label="Include vision" description="Let the model interpret images."
                    choiceLabel="Choose a vision projector" enabled={includeVision} group={auxiliaryPlan.vision}
                    selection={visionChoice} onToggle={() => selectAuxiliary({visionEnabled: !includeVision})}
                    onSelect={visionId => selectAuxiliary({visionId})}
                    disabled={pending.has("start")}
                  />
                  <DownloadAuxiliary
                    label="Include acceleration" description="Use a compatible draft to speed up generation."
                    choiceLabel="Choose a draft" enabled={includeAcceleration} group={auxiliaryPlan.acceleration}
                    selection={accelerationChoice} onToggle={() => selectAuxiliary({accelerationEnabled: !includeAcceleration})}
                    onSelect={accelerationId => selectAuxiliary({accelerationId})}
                    disabled={pending.has("start")}
                  />
                  {plannedDownloadBytes > 0 && (
                    <p className="form-help model-download-auxiliary-total">
                      {primaryAvailableLocally ? "Additional download" : "Download size"} <strong>{bytes(plannedDownloadBytes)}</strong>
                    </p>
                  )}
                </section>
              )}
              {selectedFit && selected && (
                <section
                  className="memory-estimate"
                  aria-label={showTextEstimate ? "Selected file memory estimate" : "Selected file compatibility"}
                >
                  <div className="memory-estimate-heading">
                    <div>
                      <h3>{showTextEstimate ? "Memory estimate" : "File compatibility"}</h3>
                      {showTextEstimate && <p>
                        One sequence · f16 KV cache ·{" "}
                        {settings.gpuLayers === "0"
                          ? "CPU only"
                          : settings.gpuLayers === "all"
                            ? "All GPU layers"
                            : `GPU layers: ${settings.gpuLayers}`}
                      </p>}
                    </div>
                    {showTextEstimate && <div className="estimate-context">
                      <label htmlFor="estimate-context">Context for estimate</label>
                      <Select
                        id="estimate-context"
                        aria-label="Context for estimate"
                        aria-describedby="estimate-context-help"
                        value={estimateContext}
                        onChange={(event) =>
                          setEstimateContext(Number(event.target.value))
                        }
                      >
                        <option value={0}>Model limit</option>
                        {[...new Set([4096, 8192, 16384, 32768, 65536, 131072, ...(defaultEstimateContext > 0 ? [defaultEstimateContext] : [])])].sort((a, b) => a - b).map((tokens) => (
                          <option key={tokens} value={tokens}>{number(tokens)} tokens</option>
                        ))}
                      </Select>
                      <span id="estimate-context-help">Applies only to the memory estimate.</span>
                    </div>}
                  </div>
                  {!selected.unsupportedReason && !useImageDownload && (
                    <div className="memory-inspection">
                      {selectedMetadata ? (
                        <p>{selectedMetadata.architecture
                          ? selectedMetadata.architectureSource === "metadata-namespace"
                            ? `Metadata family · ${selectedMetadata.architecture}`
                            : `GGUF architecture · ${selectedMetadata.architecture}`
                          : selectedMetadata.architectureError
                            ? "Architecture missing from the GGUF header"
                            : "GGUF header inspected"}</p>
                      ) : (
                        <>
                          {inspectionError ? (
                            <span className="form-help" role="status">Header unavailable</span>
                          ) : (
                            <span
                              className="header-inspection-status"
                              role="status"
                            >
                              {selectedKey && inspecting.has(selectedKey) ? (
                                <>
                                  <Spinner /> Reading header…
                                </>
                              ) : (
                                "Header inspection queued…"
                              )}
                            </span>
                          )}
                          <p>
                            Reads a header prefix of up to 32 MiB, without
                            loading the model. Full file verification happens
                            after download.
                          </p>
                        </>
                      )}
                    </div>
                  )}
                  {(vision || acceleration) && <p>Estimate for the selected GGUF. Optional files may require additional memory.</p>}
                  {inspectionError && (
                    <Notice tone="warning" icon="alert">
                      {inspectionError}
                    </Notice>
                  )}
                  {!showTextEstimate ? (
                    <p className="form-help">{selectedFit.reason}</p>
                  ) : (
                    <>
                      <dl className="memory-components">
                        <div>
                          <dt>
                            Encoded weights{" "}
                            <small>
                              {selectedFit.weightsSource === "tensor-data"
                                ? "tensor data"
                                : "GGUF disk proxy"}
                            </small>
                          </dt>
                          <dd>{memoryBytes(selectedFit.weightsBytes)}</dd>
                        </div>
                        <div>
                          <dt>
                            KV cache{" "}
                            <small>
                              {selectedFit.contextTokens === null ? "Model limit unknown" : `${number(selectedFit.contextTokens)} tokens`} · f16
                            </small>
                          </dt>
                          <dd>
                            {!selectedMetadata && !inspectionError
                              ? "Reading header…"
                              : memoryBytes(selectedFit.kvCacheBytes)}
                          </dd>
                        </div>
                        {selectedFit.recurrentStateBytes !== null &&
                          selectedFit.recurrentStateBytes > 0 && (
                            <div>
                              <dt>
                                Recurrent state{" "}
                                <small>one sequence · f32 · no draft</small>
                              </dt>
                              <dd>
                                {memoryBytes(selectedFit.recurrentStateBytes)}
                              </dd>
                            </div>
                          )}
                        <div>
                          <dt>
                            Working buffers{" "}
                            <small>planning reserve, not measured</small>
                          </dt>
                          <dd>
                            {memoryBytes(selectedFit.runtimeReserveBytes)}
                          </dd>
                        </div>
                        <div className="memory-total">
                          <dt>Estimated working set</dt>
                          <dd>
                            {selectedFit.estimatedBytes === null
                              ? !selectedMetadata && !inspectionError
                                ? "Reading header…"
                                : "Incomplete"
                              : memoryBytes(selectedFit.estimatedBytes)}
                          </dd>
                        </div>
                      </dl>
                      {selectedMetadata &&
                        selectedFit.kvCacheBytes === null && (
                          <p className="form-help">
                            KV cache: {selectedFit.kvCacheReason}
                          </p>
                        )}
                      <Badge tone={selectedFit.tone}>{selectedFit.label}</Badge>
                      {selectedFit.ramCapacityBytes !== null && (
                        <div className="memory-capacity">
                          <p>
                            Capacity after safety reserve:{" "}
                            <strong>
                              {memoryBytes(selectedFit.ramCapacityBytes)} RAM
                            </strong>
                            {selectedFit.vramCapacityBytes !== null && (
                              <>
                                {" "}
                                ·{" "}
                                <strong>
                                  {memoryBytes(selectedFit.vramCapacityBytes)}{" "}
                                  VRAM
                                </strong>
                              </>
                            )}
                          </p>
                          <p>
                            Available now:{" "}
                            {memoryBytes(selectedFit.ramAvailableBytes)} RAM
                            {selectedFit.vramCapacityBytes !== null && (
                              <>
                                {" "}
                                · {memoryBytes(
                                  selectedFit.vramAvailableBytes,
                                )}{" "}
                                VRAM
                              </>
                            )}
                          </p>
                          {selectedFit.currentHeadroomInsufficient && (
                            <p className="memory-pressure">
                              Available memory is below this estimate. The
                              previous primary model is unloaded on a model
                              switch; other applications may need to release
                              memory.
                            </p>
                          )}
                        </div>
                      )}
                      <Disclosure className="fit-explanation" summary="Calculation and limitations">
                        <p>{selectedFit.reason}</p>
                        <p>
                          Memory fit does not establish architecture support or
                          generation speed. llama.cpp checks runtime
                          compatibility when the file is loaded.
                        </p>
                      </Disclosure>
                    </>
                  )}
                </section>
              )}
              <p className="form-help" style={{ marginTop: 14 }}>
                Destination:{" "}
                {settings.downloadDirectory || "the configured download folder"}
                . Downloads continue while you use other pages.
              </p>
            </>
          ) : (
            <Empty icon="file" title="No GGUF files found">
              This repository may contain weights in another format.
            </Empty>
          )}
        </Modal>
      )}
    </>
  );
}
