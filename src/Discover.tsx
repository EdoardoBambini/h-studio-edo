import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "./lib/bridge";
import type {
  AppSnapshot,
  DownloadJob,
  HubFile,
  HubModel,
  Settings,
} from "./lib/types";
import {
  LatestRequest,
  mergeRepositories,
  modelFit,
  quantization,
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
  Tooltip,
  bytes,
  number,
} from "./ui";
import "./discover.css";

interface DiscoverProps {
  native: boolean;
  settings: Settings;
  system: AppSnapshot["system"] | null;
  downloads: DownloadJob[];
  onNotify: (message: string, error?: boolean) => void;
  onRefresh: () => Promise<void>;
}
function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}
function downloadable(file: HubFile) {
  return !file.unsupportedReason && !!file.sha256;
}

export function Discover({
  native,
  settings,
  system,
  downloads,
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
  const repoRequest = useRef(new LatestRequest());
  const repoSignal = useRef<AbortSignal | null>(null);
  const [pending, setPending] = useState<Set<string>>(new Set());
  const pendingRef = useRef(new Set<string>());
  const activeDownloads = downloads.filter((job) =>
    ["queued", "downloading", "verifying"].includes(job.state),
  );
  const selected = files?.find((file) => file.name === selectedFile);
  const selectedFit = useMemo(
    () =>
      selected
        ? modelFit(selected, system, settings.contextSize, settings.gpuLayers)
        : null,
    [selected, system, settings.contextSize, settings.gpuLayers],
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
  useEffect(() => () => repoRequest.current.cancel(), []);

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
    setSelectedFile("");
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
  const startSelected = () => {
    if (!repository || !selected || !downloadable(selected)) return;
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
      {!!downloads.length && (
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
                      {job.state}
                    </Badge>
                    {["queued", "downloading", "verifying"].includes(
                      job.state,
                    ) && (
                      <Button
                        small
                        icon="close"
                        busy={pending.has(`pause:${job.id}`)}
                        title={`Pause ${job.file}`}
                        onClick={() =>
                          void runOperation(
                            `pause:${job.id}`,
                            () => api.cancelDownload(job.id),
                            "Download paused; retry resumes the partial file",
                          )
                        }
                      >
                        Pause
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
                      ? `${bytes(job.bytesPerSecond)}/s`
                      : job.state === "verifying"
                        ? "Verifying SHA-256"
                        : ""}
                  </span>
                </div>
                {job.error && <p className="form-help">{job.error}</p>}
                {["failed", "paused"].includes(job.state) && (
                  <div style={{ marginTop: 10 }}>
                    <Button
                      small
                      icon="refresh"
                      busy={pending.has(`retry:${job.id}`)}
                      onClick={() =>
                        void runOperation(
                          `retry:${job.id}`,
                          () =>
                            api.startDownload(job.repo, job.file, job.revision),
                          "Download resumed",
                        )
                      }
                    >
                      Retry download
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
                disabled={!selected || !downloadable(selected)}
                title={
                  !selected
                    ? "Select a file first"
                    : selected.unsupportedReason ||
                      (!selected.sha256
                        ? "A published SHA-256 is required"
                        : undefined)
                }
                onClick={startSelected}
              >
                Download file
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
                Memory guidance uses this computer's current RAM / VRAM and the
                default context of {number(settings.contextSize)} tokens.
              </p>
              <div className="file-options">
                {files.map((file) => {
                  const fit = modelFit(
                    file,
                    system,
                    settings.contextSize,
                    settings.gpuLayers,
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
                        onChange={() => setSelectedFile(file.name)}
                        disabled={!downloadable(file)}
                      />
                      <div className="file-copy">
                        <strong>{file.name}</strong>
                        <p>
                          {bytes(file.sizeBytes)}
                          {quant ? ` · ${quant}` : ""}
                          {unavailable ? ` · ${unavailable}` : ""}
                        </p>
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
              {selectedFit && (
                <details className="fit-explanation">
                  <summary>How this estimate is calculated</summary>
                  <p>{selectedFit.reason}</p>
                  <p>
                    File size alone does not establish runtime compatibility or
                    generation speed. Architecture support is checked when
                    llama.cpp loads the file.
                  </p>
                </details>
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
