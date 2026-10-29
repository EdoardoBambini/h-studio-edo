import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "./lib/bridge";
import type {
  AppSnapshot,
  DownloadJob,
  HubFile,
  HubModel,
  ModelMemoryMetadata,
  Settings,
} from "./lib/types";
import {
  LatestRequest,
  mergeRepositories,
  modelFit,
  quantization,
  downloadAvailability,
} from "./lib/discovery";
import { Icon } from "./icons";
import {
  Badge,
  Button,
  Empty,
  Modal,
  Notice,
  PageHeading,
  Panel,
  Select,
  Tooltip,
  bytes,
  transferRate,
  number,
} from "./ui";
import "./discover.css";

interface DiscoverProps {
  native: boolean;
  settings: Settings;
  system: AppSnapshot["system"] | null;
  downloads: DownloadJob[];
  downloadsReady?: boolean;
  downloadError?: string | null;
  onNotify: (message: string, error?: boolean) => void;
  onRefresh: () => Promise<void>;
}
function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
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

export function Discover({
  native,
  settings,
  system,
  downloads,
  downloadsReady = true,
  downloadError = null,
  onNotify,
  onRefresh,
}: DiscoverProps) {
  const [query, setQuery] = useState("");
  const [models, setModels] = useState<HubModel[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [searchLoading, setSearchLoading] = useState(false);
  const [moreLoading, setMoreLoading] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [searchAttempt, setSearchAttempt] = useState(0);
  const [completedQuery, setCompletedQuery] = useState<string | null>(null);
  const searchRequest = useRef(new LatestRequest());
  const searchSignal = useRef<AbortSignal | null>(null);
  const loadingMore = useRef(false);
  const [repository, setRepository] = useState<HubModel | null>(null);
  const [files, setFiles] = useState<HubFile[] | null>(null);
  const [repoError, setRepoError] = useState<string | null>(null);
  const [selectedFile, setSelectedFile] = useState("");
  const [estimateContext, setEstimateContext] = useState(settings.contextSize);
  const [inspected, setInspected] = useState<
    Record<string, ModelMemoryMetadata>
  >({});
  const inspectionCache = useRef<Record<string, ModelMemoryMetadata>>({});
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
  const queueBlockReason = downloadError
    ? "Downloads are unavailable until their saved history can be loaded."
    : !downloadsReady
      ? "Wait for the saved download queue to finish loading."
      : undefined;
  const activeDownloads = downloads.filter((job) =>
    ["queued", "downloading", "verifying"].includes(job.state),
  );
  const selected = files?.find((file) => file.name === selectedFile);
  const selectedKey =
    repository && selected ? inspectionKey(repository.id, selected) : null;
  const selectedMetadata = selectedKey ? inspected[selectedKey] || null : null;
  const inspectionError = selectedKey
    ? inspectionErrors[selectedKey] || null
    : null;
  const selectedFit = useMemo(
    () =>
      selected
        ? modelFit(
            selected,
            system,
            estimateContext,
            settings.gpuLayers,
            selectedMetadata,
          )
        : null,
    [selected, system, estimateContext, settings.gpuLayers, selectedMetadata],
  );
  useEffect(
    () => setEstimateContext(settings.contextSize),
    [settings.contextSize],
  );

  useEffect(() => {
    if (!native) return;
    const signal = searchRequest.current.begin();
    searchSignal.current = signal;
    const term = query.trim();
    setSearchLoading(true);
    loadingMore.current = false;
    setMoreLoading(false);
    setSearchError(null);
    setNextCursor(null);
    // Old results are removed immediately so a model cannot be mistaken for a new query result.
    setModels([]);
    const timer = window.setTimeout(() => {
      void api
        .searchModels(term)
        .then((page) => {
          if (signal.aborted) return;
          setModels(page.models);
          setNextCursor(page.nextCursor);
          setCompletedQuery(term);
        })
        .catch((error) => {
          if (!signal.aborted) setSearchError(errorMessage(error));
        })
        .finally(() => {
          if (!signal.aborted) setSearchLoading(false);
        });
    }, 300);
    return () => {
      window.clearTimeout(timer);
      searchRequest.current.cancel();
    };
  }, [query, native, searchAttempt]);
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
          !file.isAuxiliary &&
          !file.unsupportedReason &&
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

  const loadMore = async () => {
    const signal = searchSignal.current;
    if (
      !nextCursor ||
      !signal ||
      signal.aborted ||
      loadingMore.current ||
      searchLoading
    )
      return;
    const cursor = nextCursor;
    loadingMore.current = true;
    setMoreLoading(true);
    setSearchError(null);
    try {
      const page = await api.searchModels(query.trim(), cursor);
      if (signal.aborted) return;
      setModels((previous) => mergeRepositories(previous, page.models));
      setNextCursor(page.nextCursor === cursor ? null : page.nextCursor);
    } catch (error) {
      if (!signal.aborted) setSearchError(errorMessage(error));
    } finally {
      if (!signal.aborted) {
        loadingMore.current = false;
        setMoreLoading(false);
      }
    }
  };
  const openRepository = (model: HubModel) => {
    const signal = repoRequest.current.begin();
    repoSignal.current = signal;
    setRepository(model);
    setFiles(null);
    setRepoError(null);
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
          preferred?.name || result.find(downloadable)?.name || "",
        );
      })
      .catch((error) => {
        if (!signal.aborted) setRepoError(errorMessage(error));
      });
  };
  const closeRepository = () => {
    repoRequest.current.cancel();
    inspectionRequest.current.cancel();
    setInspecting(new Set());
    setInspectionErrors({});
    setRepository(null);
  };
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
      await onRefresh();
    } catch (error) {
      onNotify(errorMessage(error), true);
    } finally {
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
    if (
      !repository ||
      !selected ||
      !downloadsReady ||
      !!downloadError ||
      !downloadable(selected) ||
      downloadAvailability(repository.id, selected, downloads).blocked
    )
      return;
    const repo = repository.id;
    const file = selected;
    const signal = repoSignal.current;
    void runOperation(
      "start",
      async () => {
        await api.startDownload(repo, file.name, file.revision);
        if (signal && !signal.aborted) closeRepository();
      },
      "Download started",
    );
  };

  return (
    <>
      <PageHeading
        title="Discover models"
        description="Search public GGUF repositories on Hugging Face and download verified files."
      />
      <div className="discover-search live-search">
        <div className="search-field">
          <Icon name="search" />
          <input
            value={query}
            onChange={(event) => {
              searchRequest.current.cancel();
              setQuery(event.target.value);
            }}
            placeholder="Search model family, publisher or owner/repository…"
            aria-label="Search Hugging Face models"
            maxLength={200}
            disabled={!native}
          />
          {searchLoading && <span className="spinner" aria-label="Searching" />}
          {query && (
            <button
              className="icon-button"
              aria-label="Clear search"
              onClick={() => {
                searchRequest.current.cancel();
                setQuery("");
              }}
            >
              <Icon name="close" />
            </button>
          )}
        </div>
      </div>
      {(!!downloads.length || !downloadsReady || !!downloadError) && (
        <Panel
          title="Downloads"
          icon="download"
          action={
            <Badge tone={activeDownloads.length ? "success" : "neutral"}>
              {activeDownloads.length} active
            </Badge>
          }
        >
          <div className="panel-body downloads-list">
            {downloadError ? (
              <Notice tone="warning">
                Download history could not be loaded: {downloadError}
              </Notice>
            ) : !downloadsReady ? (
              <Notice icon="clock">Restoring downloads…</Notice>
            ) : null}
            {downloads.map((job) => (
              <div className="download-row" key={job.id}>
                <div className="download-top">
                  <strong>{job.file}</strong>
                  <div className="inline-actions">
                    <Badge
                      tone={
                        job.state === "failed"
                          ? "error"
                          : job.state === "completed"
                            ? "success"
                            : "neutral"
                      }
                    >
                      {pending.has(`pause:${job.id}`)
                        ? "Pausing…"
                        : pending.has(`resume:${job.id}`)
                          ? "Resuming…"
                          : job.state}
                    </Badge>
                    {((
                      ["queued", "downloading", "verifying"].includes(job.state) &&
                      !pending.has(`resume:${job.id}`)
                    ) || pending.has(`pause:${job.id}`)) && (
                      <Button
                        small
                        icon="close"
                        busy={pending.has(`pause:${job.id}`)}
                        disabled={!native}
                        disabledReason="Downloads are managed by the desktop app."
                        title={`Pause ${job.file}`}
                        onClick={() =>
                          void runOperation(
                            `pause:${job.id}`,
                            () => api.cancelDownload(job.id),
                            "Download paused. Resume to continue from the saved partial file.",
                          )
                        }
                      >
                        {pending.has(`pause:${job.id}`) ? "Pausing…" : "Pause"}
                      </Button>
                    )}
                  </div>
                </div>
                <div className="meter">
                  <i
                    style={{
                      width: `${
                        job.totalBytes
                          ? Math.min(
                              100,
                              (job.downloadedBytes / job.totalBytes) * 100,
                            )
                          : 0
                      }%`,
                    }}
                  />
                </div>
                <div className="download-meta">
                  <span>
                    {bytes(job.downloadedBytes)} / {bytes(job.totalBytes)}
                  </span>
                  <span>
                    {job.bytesPerSecond
                      ? transferRate(job.bytesPerSecond)
                      : job.state === "verifying"
                        ? "Verifying SHA-256"
                        : ""}
                  </span>
                </div>
                {job.error && <p className="form-help">{job.error}</p>}
                {((
                  ["failed", "paused"].includes(job.state) &&
                  !pending.has(`pause:${job.id}`)
                ) || pending.has(`resume:${job.id}`)) && (
                  <div style={{ marginTop: 10 }}>
                    <Button
                      small
                      icon="refresh"
                      busy={pending.has(`resume:${job.id}`)}
                      disabled={!native || !!queueBlockReason}
                      disabledReason={
                        !native
                          ? "Downloads are managed by the desktop app."
                          : queueBlockReason
                      }
                      onClick={() => {
                        if (queueBlockReason) return;
                        void runOperation(
                          `resume:${job.id}`,
                          () => api.resumeDownload(job.id),
                          "Download resumed",
                        );
                      }}
                    >
                      {pending.has(`resume:${job.id}`)
                        ? "Resuming…"
                        : job.state === "failed"
                          ? "Retry download"
                          : "Resume download"}
                    </Button>
                  </div>
                )}
              </div>
            ))}
          </div>
        </Panel>
      )}
      <div className="catalog-results" aria-busy={searchLoading}>
        {!native ? (
          <Panel>
            <Empty icon="compass" title="Desktop app required">
              Model search and downloads are available in the desktop app.
            </Empty>
          </Panel>
        ) : (
          <>
            <div
              className="catalog-result-status"
              role="status"
              aria-live="polite"
            >
              {searchLoading
                ? "Searching Hugging Face…"
                : `${number(models.length)} repositories${
                    completedQuery
                      ? ` for “${completedQuery}”`
                      : " · Popular GGUF models"
                  } · Sorted by downloads`}
            </div>
            {searchError && (
              <Notice tone="warning" icon="alert">
                {searchError}
                {models.length === 0 && (
                  <Button
                    small
                    icon="refresh"
                    onClick={() => setSearchAttempt((attempt) => attempt + 1)}
                  >
                    Retry search
                  </Button>
                )}
              </Notice>
            )}
            {models.length > 0 ? (
              <>
                <div className="discover-grid">
                  {models.map((model) => (
                    <article className="catalog-card" key={model.id}>
                      <div className="catalog-card-top">
                        <span className="catalog-author">
                          <Icon name="globe" />
                          {model.id.split("/")[0]}
                        </span>
                        <Badge tone="neutral">GGUF</Badge>
                      </div>
                      <h3>
                        {model.id.split("/").slice(1).join("/") || model.id}
                      </h3>
                      <div className="catalog-meta">
                        <span>
                          <Icon name="download" />
                          {number(model.downloads)} downloads
                        </span>
                        <span>{number(model.likes)} likes</span>
                      </div>
                      <div className="catalog-card-footer">
                        <span className="tiny">
                          {model.tags
                            .find((tag) => tag.startsWith("license:"))
                            ?.replace("license:", "") ||
                            "Check the model license"}
                        </span>
                        <Button
                          small
                          icon="arrowRight"
                          onClick={() => openRepository(model)}
                        >
                          View files
                        </Button>
                      </div>
                    </article>
                  ))}
                </div>
                <div className="catalog-pagination">
                  {nextCursor ? (
                    <Button
                      icon="plus"
                      busy={moreLoading}
                      onClick={() => void loadMore()}
                    >
                      Load more repositories
                    </Button>
                  ) : (
                    <p className="form-help">End of results</p>
                  )}
                </div>
              </>
            ) : !searchLoading && !searchError ? (
              <Panel>
                <Empty icon="search" title="No GGUF repositories found">
                  Try a model family, publisher or repository name.
                </Empty>
              </Panel>
            ) : searchLoading ? (
              <Panel>
                <Empty icon="search" title="Searching…">
                  <span className="spinner" />
                </Empty>
              </Panel>
            ) : null}
          </>
        )}
      </div>
      {repository && (
        <Modal
          title={repository.id}
          description="Choose a GGUF file to download."
          onClose={closeRepository}
          footer={
            <>
              <Button onClick={closeRepository}>Close</Button>
              <Button
                variant="primary"
                icon="download"
                busy={pending.has("start")}
                disabled={
                  !!queueBlockReason ||
                  !selected ||
                  !downloadable(selected) ||
                  downloadAvailability(repository.id, selected, downloads)
                    .blocked
                }
                title={
                  queueBlockReason ||
                  (!selected
                    ? "Select a file first"
                    : downloadAvailability(repository.id, selected, downloads)
                        .reason ||
                      selected.unsupportedReason ||
                      (!selected.sha256
                        ? "A published SHA-256 is required"
                        : undefined))
                }
                onClick={startSelected}
              >
                {selected &&
                downloadAvailability(repository.id, selected, downloads).blocked
                  ? downloadAvailability(repository.id, selected, downloads)
                      .label
                  : "Download file"}
              </Button>
            </>
          }
        >
          {repoError ? (
            <Notice tone="warning" icon="alert">
              {repoError}
              <Button
                small
                icon="refresh"
                onClick={() => openRepository(repository)}
              >
                Retry
              </Button>
            </Notice>
          ) : files === null ? (
            <Empty icon="download" title="Reading the repository…">
              <span className="spinner" />
            </Empty>
          ) : files.length ? (
            <>
              <p className="section-caption">
                File sizes are disk sizes. Memory guidance updates automatically
                for all runnable files as their headers are read. Initial badges
                check weights only; context, recurrent state and runtime buffers
                are included after inspection.
              </p>
              <div className="file-options">
                {files.map((file) => {
                  const fit = modelFit(
                    file,
                    system,
                    estimateContext,
                    settings.gpuLayers,
                    inspected[inspectionKey(repository.id, file)] || null,
                  );
                  const availability = downloadAvailability(
                    repository.id,
                    file,
                    downloads,
                  );
                  const quant = quantization(file.name);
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
                          content={unavailable || fit.reason}
                          focusable
                          className="fit-explanation-trigger"
                        >
                          <Badge tone={fit.tone}>{fit.label}</Badge>
                        </Tooltip>
                      </div>
                    </label>
                  );
                })}
              </div>
              {selectedFit && selected && (
                <section
                  className="memory-estimate"
                  aria-label="Selected file memory estimate"
                >
                  <div className="memory-estimate-heading">
                    <div>
                      <h3>Memory estimate</h3>
                      <p>
                        One sequence · f16 KV cache ·{" "}
                        {settings.gpuLayers === "0"
                          ? "CPU only"
                          : settings.gpuLayers === "all"
                            ? "All GPU layers"
                            : `GPU layers: ${settings.gpuLayers}`}
                      </p>
                    </div>
                    <label className="estimate-context">
                      Context tokens
                      <Select
                        id="estimate-context"
                        value={estimateContext}
                        onChange={(event) =>
                          setEstimateContext(Number(event.target.value))
                        }
                      >
                        <option value={0}>Model maximum</option>
                        {[...new Set([4096, 8192, 16384, 32768, 65536, 131072, ...(estimateContext > 0 ? [estimateContext] : [])])].sort((a, b) => a - b).map((tokens) => (
                          <option key={tokens} value={tokens}>{number(tokens)} tokens</option>
                        ))}
                      </Select>
                    </label>
                  </div>
                  {!selected.isAuxiliary && !selected.unsupportedReason && (
                    <div className="memory-inspection">
                      {selectedMetadata ? (
                        <p>
                          Header inspected ·{" "}
                          {selectedMetadata.architecture ||
                            "Unknown architecture"}
                          . This preview does not change a profile.
                        </p>
                      ) : (
                        <>
                          {inspectionError ? (
                            <Button
                              small
                              icon="refresh"
                              disabled={!native}
                              onClick={() =>
                                setInspectionAttempt((value) => value + 1)
                              }
                            >
                              Retry estimate
                            </Button>
                          ) : (
                            <span
                              className="header-inspection-status"
                              role="status"
                            >
                              {selectedKey && inspecting.has(selectedKey) ? (
                                <>
                                  <span className="spinner" /> Reading header…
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
                  {inspectionError && (
                    <Notice tone="warning" icon="alert">
                      {inspectionError}
                    </Notice>
                  )}
                  {selected.isAuxiliary || selected.unsupportedReason ? (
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
                              {selectedFit.contextTokens === null ? "Model maximum unknown" : `${number(selectedFit.contextTokens)} tokens`} · f16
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
                      <details className="fit-explanation">
                        <summary>Calculation and limitations</summary>
                        <p>{selectedFit.reason}</p>
                        <p>
                          Memory fit does not establish architecture support or
                          generation speed. llama.cpp checks runtime
                          compatibility when the file is loaded.
                        </p>
                      </details>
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
