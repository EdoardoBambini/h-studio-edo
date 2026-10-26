import { useCallback, useEffect, useState } from "react";
import { version } from "../package.json";
import { api, DEFAULT_SETTINGS, isNative } from "./lib/bridge";
import type {
  AppSnapshot,
  Settings,
  ScannedModel,
  HubModel,
  HubFile,
} from "./lib/types";
import { Icon, type IconName } from "./icons";
import {
  Badge,
  Button,
  Empty,
  Modal,
  Notice,
  PageHeading,
  Panel,
  StatCard,
  Switch,
  bytes,
  number,
  percentage,
  relativeTime,
} from "./ui";
import { Connections } from "./Connections";
import { Sessions } from "./Sessions";
import "./styles.css";
type Page =
  | "overview"
  | "library"
  | "discover"
  | "sessions"
  | "connections"
  | "settings";
type Toast = { id: number; text: string; error: boolean };
const NAV: { id: Page; label: string; icon: IconName }[] = [
  { id: "overview", label: "Overview", icon: "grid" },
  { id: "library", label: "Model library", icon: "folder" },
  { id: "discover", label: "Discover", icon: "compass" },
  { id: "sessions", label: "Activity", icon: "activity" },
  { id: "connections", label: "Connections", icon: "plug" },
];
function readableError(e: unknown) {
  return e instanceof Error ? e.message : String(e);
}
export default function App() {
  const [page, setPage] = useState<Page>("overview");
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [settingsDraft, setSettingsDraft] =
    useState<Settings>(DEFAULT_SETTINGS);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [library, setLibrary] = useState<ScannedModel[]>([]);
  const [search, setSearch] = useState("");
  const [catalog, setCatalog] = useState<HubModel[] | null>(null);
  const [repository, setRepository] = useState<HubModel | null>(null);
  const [hubFiles, setHubFiles] = useState<HubFile[] | null>(null);
  const [repoError, setRepoError] = useState<string | null>(null);
  const [selectedFile, setSelectedFile] = useState<string>("");
  const [detail, setDetail] = useState<ScannedModel | null>(null);
  const [librarySearch, setLibrarySearch] = useState("");
  const native = isNative();
  const notify = useCallback((text: string, error = false) => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-3), { id, text, error }]);
    window.setTimeout(
      () => setToasts((t) => t.filter((x) => x.id !== id)),
      6000,
    );
  }, []);
  const refresh = useCallback(async () => {
    if (!native) return;
    try {
      const s = await api.getSnapshot();
      setSnapshot(s);
      if (s.library) setLibrary(s.library);
      setError(null);
    } catch (e) {
      setError(readableError(e));
    }
  }, [native]);
  useEffect(() => {
    if (!native) return;
    let live = true;
    api
      .getSettings()
      .then((s) => {
        if (live) {
          setSettings(s);
          setSettingsDraft(s);
        }
      })
      .catch((e) => setError(readableError(e)));
    void refresh();
    const id = window.setInterval(() => void refresh(), 2500);
    return () => {
      live = false;
      clearInterval(id);
    };
  }, [native, refresh]);
  const action = async (
    key: string,
    fn: () => Promise<unknown>,
    success?: string,
  ) => {
    if (busy) return;
    setBusy(key);
    try {
      await fn();
      if (success) notify(success);
      await refresh();
    } catch (e) {
      notify(readableError(e), true);
    } finally {
      setBusy(null);
    }
  };
  const persist = async (next: Settings) => {
    const saved = await api.saveSettings(next);
    setSettings(saved);
    setSettingsDraft(saved);
    return saved;
  };
  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      notify("Copied to clipboard");
    } catch {
      notify(
        "Clipboard is unavailable. Select and copy the text manually.",
        true,
      );
    }
  };
  const addFolders = () =>
    action(
      "folders",
      async () => {
        const dirs = await api.chooseDirectories();
        if (!dirs.length) return;
        await persist({
          ...settings,
          modelDirectories: [
            ...new Set([...settings.modelDirectories, ...dirs]),
          ],
        });
        setLibrary(await api.scanModels());
      },
      "Model folders updated",
    );
  const removeFolder = (path: string) =>
    action(
      "folders",
      async () => {
        await persist({
          ...settings,
          modelDirectories: settings.modelDirectories.filter((p) => p !== path),
        });
        setLibrary(await api.scanModels());
      },
      "Folder removed from scanning",
    );
  const expose = (model: ScannedModel) =>
    action(
      `expose:${model.id}`,
      async () => {
        await persist({
          ...settings,
          exposedModelPaths: model.exposed
            ? settings.exposedModelPaths.filter((p) => p !== model.path)
            : [...settings.exposedModelPaths, model.path],
        });
        setLibrary(await api.scanModels());
      },
      model.exposed
        ? "Model removed from API catalog"
        : "Model added to API catalog",
    );
  const scan = () =>
    action(
      "scan",
      async () => {
        setLibrary(await api.scanModels());
      },
      "Model library scanned",
    );
  const searchModels = () =>
    action("search", async () => {
      if (!search.trim()) return;
      setCatalog(await api.searchModels(search.trim()));
    });
  const openRepo = (model: HubModel) => {
    setRepository(model);
    setRepoError(null);
    setHubFiles(null);
    setSelectedFile("");
    void action("files", async () => {
      try {
        const files = await api.listRepositoryFiles(model.id);
        setHubFiles(files);
        setSelectedFile(
          files.find(
            (f) =>
              !f.isAuxiliary &&
              !f.unsupportedReason &&
              f.sha256 &&
              f.name.includes("Q4_K_M"),
          )?.name ||
            files.find(
              (f) => !f.isAuxiliary && !f.unsupportedReason && f.sha256,
            )?.name ||
            "",
        );
      } catch (e) {
        setRepoError(readableError(e));
        throw e;
      }
    });
  };
  const useModel = (model: ScannedModel) =>
    action(
      `load:${model.id}`,
      async () => {
        const currentlyLoaded = snapshot?.models.some(
          (m) => m.id === model.id && ["loaded", "running"].includes(m.state),
        );
        if (currentlyLoaded) {
          await api.unloadModel(model.id);
          return;
        }
        const runnerIsReady = ["running", "ready"].includes(
          snapshot?.runner.state || "",
        );
        if (!runnerIsReady) {
          if (!model.exposed) {
            await persist({
              ...settings,
              exposedModelPaths: [
                ...new Set([...settings.exposedModelPaths, model.path]),
              ],
            });
            setLibrary(await api.scanModels());
          }
          await api.startRunner();
          const deadline = Date.now() + 30_000;
          let ready = false;
          while (Date.now() < deadline) {
            const next = await api.getSnapshot();
            setSnapshot(next);
            if (["running", "ready"].includes(next.runner.state)) {
              ready = true;
              break;
            }
            if (["failed", "error"].includes(next.runner.state))
              throw new Error(
                next.runner.error ||
                  "The runner could not start. Check the Activity log.",
              );
            await new Promise((resolve) => window.setTimeout(resolve, 600));
          }
          if (!ready)
            throw new Error(
              "The runner is still starting. Check its status in Overview, then try loading the model again.",
            );
        }
        await api.loadModel(model.id);
      },
      snapshot?.models.some(
        (m) => m.id === model.id && ["loaded", "running"].includes(m.state),
      )
        ? "Model unloaded"
        : "Model loaded and available to your clients",
    );
  const startDownload = () =>
    action(
      "download",
      async () => {
        const file = hubFiles?.find((f) => f.name === selectedFile);
        if (!repository || !file) return;
        await api.startDownload(repository.id, file.name, file.revision);
        setRepository(null);
      },
      "Download started. The GGUF will be verified before it enters your library.",
    );
  const runner = snapshot?.runner;
  const running = runner?.state === "running" || runner?.state === "ready";
  const transitioning = ["starting", "loading", "stopping"].includes(
    runner?.state || "",
  );
  const loaded =
    snapshot?.models.filter(
      (m) => m.state === "loaded" || m.state === "running",
    ) || [];
  const activeModel = loaded[0];
  const exposed = library.filter((m) => m.exposed && !m.isAuxiliary);
  const gpu = snapshot?.system.gpu;
  const activeDownloads =
    snapshot?.downloads.filter((d) =>
      ["queued", "downloading", "verifying"].includes(d.state),
    ) || [];
  const processing =
    snapshot?.slots.filter((s) =>
      ["processing", "generating", "busy"].includes(s.state),
    ) || [];
  const runnerState = !native ? "Desktop preview" : runner?.state || "Checking";
  const navigate = (p: Page) => {
    setPage(p);
    window.scrollTo(0, 0);
  };
  return (
    <div className="app">
      <aside className="sidebar">
        <a
          href="#"
          className="brand"
          aria-label="Llama Deck overview"
          onClick={(e) => {
            e.preventDefault();
            navigate("overview");
          }}
        >
          <div className="brand-mark">
            <Icon name="layers" />
          </div>
          <span>Llama Deck</span>
        </a>
        <div className="workspace">
          <div className="workspace-avatar">
            <Icon name="harddrive" />
          </div>
          <div className="workspace-copy">
            <div className="workspace-name">Local workspace</div>
            <div className="workspace-meta">
              {snapshot?.system.hostname || "Your computer"}
            </div>
          </div>
          <Icon
            name="chevronDown"
            style={{ width: 12, height: 12, color: "#7b7b7b" }}
          />
        </div>
        <div className="nav-label">Workspace</div>
        <nav className="nav-list" aria-label="Main navigation">
          {NAV.map((item) => (
            <button
              key={item.id}
              className={`nav-item ${page === item.id ? "active" : ""}`}
              onClick={() => navigate(item.id)}
              title={item.label}
              aria-current={page === item.id ? "page" : undefined}
            >
              <Icon name={item.icon} />
              <span>{item.label}</span>
              {item.id === "library" && library.length > 0 && (
                <b className="nav-count">{library.length}</b>
              )}
              {item.id === "sessions" && processing.length > 0 && (
                <b className="nav-count">{processing.length}</b>
              )}
            </button>
          ))}
        </nav>
        <div className="sidebar-bottom">
          <button
            className={`nav-item ${page === "settings" ? "active" : ""}`}
            onClick={() => navigate("settings")}
            title="Settings"
          >
            <Icon name="settings" />
            <span>Settings</span>
          </button>
          <div className="local-note">
            <strong>
              <Icon name="shield" style={{ height: 13, width: 13 }} /> Yours,
              locally.
            </strong>
            One app. Your models.
            <br />
            No cloud required for inference.
          </div>
          <div className="version-line">
            <span>Llama Deck</span>
            <span>v{version}</span>
          </div>
        </div>
      </aside>
      <main className="main">
        <div className="topbar">
          <div className="breadcrumb">
            <span>Workspace</span>
            <Icon name="chevron" style={{ width: 11, height: 11 }} />
            <strong>
              {page === "settings"
                ? "Settings"
                : NAV.find((n) => n.id === page)?.label}
            </strong>
          </div>
          <div className="topbar-right">
            <div className={`connection-pill ${!running ? "offline" : ""}`}>
              <span className={`dot ${!running ? "gray" : ""}`} />
              {running
                ? "Runner online"
                : runnerState === "stopped"
                  ? "Runner stopped"
                  : runnerState}
            </div>
            <button
              className="icon-button"
              onClick={() => void refresh()}
              disabled={!native}
              aria-label="Refresh status"
              title="Refresh status"
            >
              <Icon name="refresh" />
            </button>
            <button
              className="icon-button"
              onClick={() => navigate("settings")}
              aria-label="Open settings"
            >
              <Icon name="settings" />
            </button>
          </div>
        </div>
        <div className="content">
          {!native && (
            <Notice icon="info">
              <strong>You’re viewing the desktop interface.</strong> The bundled
              runner, local files and GPU monitoring are available when you open
              the installed app.
            </Notice>
          )}
          {error && (
            <Notice tone="warning" icon="alert">
              {error}
            </Notice>
          )}
          {page === "overview" && (
            <>
              <PageHeading
                title="Your inference workspace"
                description="Everything running locally. Everything under your control."
              >
                <Button
                  icon="refresh"
                  disabled={!native || !!busy}
                  onClick={() => void refresh()}
                >
                  Refresh
                </Button>
                <Button
                  variant={running ? "" : "primary"}
                  icon={running ? "stop" : "play"}
                  busy={busy === "runner"}
                  disabled={!native || !!busy || transitioning}
                  onClick={() =>
                    void action(
                      "runner",
                      () => (running ? api.stopRunner() : api.startRunner()),
                      running ? "Runner stopped" : "Runner started",
                    )
                  }
                >
                  {running ? "Stop runner" : "Start runner"}
                </Button>
              </PageHeading>
              <div className="grid stats">
                <StatCard
                  label="Generation rate"
                  value={number(snapshot?.metrics.generationTokensPerSecond, 1)}
                  unit="tok/s"
                  icon="bolt"
                  foot={
                    snapshot?.metrics.source
                      ? "Average reported by llama.cpp"
                      : "Waiting for an inference request"
                  }
                />
                <StatCard
                  label="GPU memory"
                  value={
                    gpu?.memoryUsedBytes != null
                      ? number(gpu.memoryUsedBytes / 1e9, 1)
                      : "—"
                  }
                  unit={
                    gpu?.memoryTotalBytes
                      ? `/ ${number(gpu.memoryTotalBytes / 1e9, 0)} GB`
                      : "GB"
                  }
                  icon="gpu"
                  foot={gpu?.name || "GPU telemetry unavailable"}
                  progress={
                    gpu?.memoryUsedBytes != null && gpu.memoryTotalBytes
                      ? (100 * gpu.memoryUsedBytes) / gpu.memoryTotalBytes
                      : null
                  }
                />
                <StatCard
                  label="CPU utilization"
                  value={snapshot ? number(snapshot.system.cpuPercent, 1) : "—"}
                  unit="%"
                  icon="cpu"
                  foot={snapshot?.system.cpuName || "Native host monitoring"}
                  progress={snapshot?.system.cpuPercent}
                />
                <StatCard
                  label="Active slots"
                  value={snapshot ? number(processing.length) : "—"}
                  unit={snapshot ? `/ ${snapshot.slots.length}` : ""}
                  icon="activity"
                  foot={
                    snapshot?.metrics.requestsDeferred
                      ? `${snapshot.metrics.requestsDeferred} requests queued`
                      : "Inference work, across all clients"
                  }
                />
              </div>
              <div className="dashboard-grid">
                <div>
                  <Panel
                    title="Runner"
                    icon="layers"
                    className="runner-panel"
                    action={
                      <Badge tone={running ? "success" : "neutral"}>
                        <span className={`dot ${running ? "" : "gray"}`} />
                        {runnerState}
                      </Badge>
                    }
                  >
                    <div className="panel-body">
                      <div className="runner-summary">
                        <div className="runner-model-icon">
                          <Icon name="layers" />
                        </div>
                        <div className="runner-model-copy">
                          <h3>
                            {activeModel?.name || "Your next model starts here"}
                          </h3>
                          <p>
                            {activeModel
                              ? activeModel.id
                              : running
                                ? "Runner is ready. Load a model from your library."
                                : "A bundled llama.cpp runtime, managed by Llama Deck."}
                          </p>
                        </div>
                        {activeModel && <Badge tone="success">Loaded</Badge>}
                      </div>
                      <dl className="info-grid">
                        <div>
                          <dt>Runtime</dt>
                          <dd>{runner?.version || "llama.cpp"}</dd>
                        </div>
                        <div>
                          <dt>Context window</dt>
                          <dd>
                            {number(
                              activeModel?.contextSize || settings.contextSize,
                            )}{" "}
                            tokens
                          </dd>
                        </div>
                        <div>
                          <dt>API endpoint</dt>
                          <dd>127.0.0.1:{settings.apiPort}</dd>
                        </div>
                      </dl>
                      <div className="runner-footer">
                        <span
                          className={`status-inline ${running ? "success" : ""}`}
                        >
                          <span className={`dot ${running ? "" : "gray"}`} />
                          {running
                            ? `Listening locally${runner?.pid ? ` · PID ${runner.pid}` : ""}`
                            : "Ready when you are"}
                        </span>
                        <Button
                          icon="folder"
                          small
                          onClick={() => navigate("library")}
                        >
                          Choose a model
                        </Button>
                      </div>
                    </div>
                  </Panel>
                  <Panel
                    title="Recent activity"
                    icon="activity"
                    action={
                      <span className="tiny muted">Live runtime log</span>
                    }
                  >
                    {snapshot?.logs.length ? (
                      <ul className="activity-list">
                        {snapshot.logs
                          .slice(-5)
                          .reverse()
                          .map((log, i) => (
                            <li
                              className="activity-row"
                              key={`${log.timestamp}-${i}`}
                            >
                              <div className="activity-symbol">
                                <Icon
                                  name={
                                    log.level === "error"
                                      ? "alert"
                                      : log.message
                                            .toLowerCase()
                                            .includes("model")
                                        ? "layers"
                                        : "terminal"
                                  }
                                />
                              </div>
                              <div className="activity-copy">
                                <strong>{log.message}</strong>
                                <p>{log.level}</p>
                              </div>
                              <span className="activity-time">
                                {relativeTime(log.timestamp)}
                              </span>
                            </li>
                          ))}
                      </ul>
                    ) : (
                      <Empty icon="activity" title="A quiet workspace">
                        Runner events and model activity will appear here.
                      </Empty>
                    )}
                  </Panel>
                </div>
                <div className="stack">
                  <Panel
                    title="System resources"
                    icon="gpu"
                    action={
                      <Badge tone="neutral">
                        {snapshot?.system.os || "This computer"}
                      </Badge>
                    }
                  >
                    <div className="panel-body">
                      <div className="utilization-section">
                        <Meter
                          label="GPU utilization"
                          value={gpu?.usagePercent}
                          right={percentage(gpu?.usagePercent)}
                        />
                        <Meter
                          label="System memory"
                          value={
                            snapshot?.system.memoryTotalBytes
                              ? (100 * snapshot.system.memoryUsedBytes) /
                                snapshot.system.memoryTotalBytes
                              : null
                          }
                          right={
                            snapshot
                              ? `${bytes(snapshot.system.memoryUsedBytes)} / ${bytes(snapshot.system.memoryTotalBytes)}`
                              : "—"
                          }
                        />
                      </div>
                      <div className="metric-grid">
                        <div>
                          <span>GPU temperature</span>
                          <strong>
                            {gpu?.temperatureC != null
                              ? `${number(gpu.temperatureC)} °C`
                              : "—"}
                          </strong>
                        </div>
                        <div>
                          <span>Power draw</span>
                          <strong>
                            {gpu?.powerWatts != null
                              ? `${number(gpu.powerWatts)} W`
                              : "—"}
                          </strong>
                        </div>
                        <div>
                          <span>API latency</span>
                          <strong>
                            {runner?.latencyMs != null
                              ? `${number(runner.latencyMs)} ms`
                              : "—"}
                          </strong>
                        </div>
                        <div>
                          <span>Prompt processing</span>
                          <strong>
                            {snapshot?.metrics.promptTokensPerSecond != null
                              ? `${number(snapshot.metrics.promptTokensPerSecond)} tok/s`
                              : "—"}
                          </strong>
                        </div>
                      </div>
                    </div>
                  </Panel>
                  <Panel
                    title="Your model collection"
                    icon="folder"
                    action={
                      <button
                        className="subtle-link"
                        onClick={() => navigate("library")}
                      >
                        View library <Icon name="arrowRight" />
                      </button>
                    }
                  >
                    <div className="panel-body">
                      <div
                        style={{
                          display: "flex",
                          alignItems: "baseline",
                          gap: 8,
                          marginBottom: 18,
                        }}
                      >
                        <strong
                          style={{
                            fontSize: 29,
                            fontWeight: 500,
                            letterSpacing: -1,
                          }}
                        >
                          {library.length || "0"}
                        </strong>
                        <span className="tiny muted">
                          models across {settings.modelDirectories.length}{" "}
                          folders
                        </span>
                      </div>
                      <div className="quick-card">
                        <Icon name="compass" />
                        <div>
                          <h3>Find your next model</h3>
                          <p>
                            Browse GGUF models on Hugging Face and download
                            straight into your library.
                          </p>
                          <button
                            className="subtle-link"
                            onClick={() => navigate("discover")}
                          >
                            Explore models <Icon name="arrowRight" />
                          </button>
                        </div>
                      </div>
                    </div>
                  </Panel>
                </div>
              </div>
              <footer className="footer-note">
                <span>
                  <Icon name="shield" /> Inference stays on this computer.
                </span>
                <span>
                  {snapshot
                    ? `Last updated ${new Date(snapshot.timestamp).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" })}`
                    : "No native telemetry in browser preview"}
                </span>
              </footer>
            </>
          )}
          {page === "library" && (
            <>
              <PageHeading
                title="Model library"
                description="Your GGUF collection. Choose what your API makes available."
              >
                <Button
                  icon="refresh"
                  busy={busy === "scan"}
                  disabled={!native || !!busy}
                  onClick={scan}
                >
                  Scan folders
                </Button>
                <Button
                  icon="plus"
                  variant="primary"
                  busy={busy === "folders"}
                  disabled={!native || !!busy || running}
                  onClick={addFolders}
                >
                  Add folder
                </Button>
              </PageHeading>
              {running && (
                <Notice>
                  Stop the runner to change scanned folders or the exposed API
                  catalog. You can load and unload already exposed models while
                  it runs.{" "}
                  <button
                    className="subtle-link"
                    style={{ marginTop: 7 }}
                    onClick={() =>
                      void action(
                        "runner",
                        () => api.stopRunner(),
                        "Runner stopped; you can now edit the catalog",
                      )
                    }
                  >
                    Stop runner to edit <Icon name="arrowRight" />
                  </button>
                </Notice>
              )}
              <div className="folders">
                {settings.modelDirectories.map((path) => (
                  <div key={path} className="folder-chip" title={path}>
                    <Icon name="folder" />
                    <span>{path}</span>
                    <button
                      onClick={() => removeFolder(path)}
                      disabled={!!busy || running}
                      aria-label={`Remove ${path} from scanning`}
                    >
                      <Icon name="close" />
                    </button>
                  </div>
                ))}
              </div>
              <div className="toolbar">
                <div className="search-field">
                  <Icon name="search" />
                  <input
                    placeholder="Filter your models…"
                    value={librarySearch}
                    onChange={(e) => setLibrarySearch(e.target.value)}
                    aria-label="Filter local models"
                  />
                </div>
                <span className="tiny muted">
                  {exposed.length} exposed to API ·{" "}
                  {bytes(library.reduce((a, m) => a + m.sizeBytes, 0))} on disk
                </span>
              </div>
              <Panel>
                {library.length ? (
                  <div className="table-wrap">
                    <table className="model-table">
                      <thead>
                        <tr>
                          <th>Model</th>
                          <th>Quantization</th>
                          <th>Size</th>
                          <th>API access</th>
                          <th />
                        </tr>
                      </thead>
                      <tbody>
                        {library
                          .filter((m) =>
                            (m.name + m.path)
                              .toLowerCase()
                              .includes(librarySearch.toLowerCase()),
                          )
                          .map((model) => (
                            <tr key={model.id}>
                              <td>
                                <button
                                  className="table-name"
                                  onClick={() => setDetail(model)}
                                  style={{ textAlign: "left", padding: 0 }}
                                >
                                  <div className="model-tile-icon">
                                    <Icon
                                      name={
                                        model.isAuxiliary ? "plug" : "layers"
                                      }
                                    />
                                  </div>
                                  <div>
                                    <div className="model-title">
                                      {model.name}
                                    </div>
                                    <div
                                      className="model-path"
                                      title={model.path}
                                    >
                                      {model.path}
                                    </div>
                                  </div>
                                </button>
                              </td>
                              <td>
                                <Badge tone="neutral">
                                  {model.quantization || "GGUF"}
                                </Badge>
                              </td>
                              <td>{bytes(model.sizeBytes)}</td>
                              <td>
                                {model.isAuxiliary ? (
                                  <Badge tone="neutral">Auxiliary</Badge>
                                ) : (
                                  <Switch
                                    checked={model.exposed}
                                    onChange={() => expose(model)}
                                    label={`Expose ${model.name} to API`}
                                    disabled={!!busy || running}
                                  />
                                )}
                              </td>
                              <td>
                                <div className="inline-actions">
                                  {!model.isAuxiliary && (
                                    <Button
                                      small
                                      icon={
                                        loaded.some((m) => m.id === model.id)
                                          ? "stop"
                                          : "play"
                                      }
                                      disabled={
                                        !!busy || (running && !model.exposed)
                                      }
                                      busy={busy === `load:${model.id}`}
                                      title={
                                        running && !model.exposed
                                          ? "Stop the runner to add this model to the API catalog"
                                          : loaded.length &&
                                              !loaded.some(
                                                (m) => m.id === model.id,
                                              )
                                            ? "Switching unloads the currently loaded model"
                                            : "Expose this model, start the runner and load it"
                                      }
                                      onClick={() => useModel(model)}
                                    >
                                      {loaded.some((m) => m.id === model.id)
                                        ? "Unload"
                                        : loaded.length
                                          ? "Switch model"
                                          : "Use model"}
                                    </Button>
                                  )}
                                  <button
                                    className="icon-button"
                                    onClick={() => setDetail(model)}
                                    aria-label={`View ${model.name} details`}
                                  >
                                    <Icon name="chevron" />
                                  </button>
                                </div>
                              </td>
                            </tr>
                          ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <Empty
                    icon="folder"
                    title="Build your local collection"
                    action={
                      <Button
                        icon="plus"
                        disabled={!native || !!busy}
                        onClick={addFolders}
                      >
                        Choose a model folder
                      </Button>
                    }
                  >
                    Add a folder containing GGUF models, including your LM
                    Studio download folder. Scanning reads files in place.
                  </Empty>
                )}
              </Panel>
              <div className="quick-card" style={{ marginTop: 21 }}>
                <Icon name="info" />
                <div>
                  <h3>Many models on disk. One model in GPU memory.</h3>
                  <p>
                    Exposing a model adds it to the API catalog. Switching
                    models unloads the previous model. Draft models and vision
                    projectors are listed as auxiliary files and stay out of the
                    catalog.
                  </p>
                </div>
              </div>
            </>
          )}
          {page === "discover" && (
            <>
              <PageHeading
                title="Discover models"
                description="A direct path from Hugging Face to your local workspace."
              />
              <form
                className="discover-search"
                onSubmit={(e) => {
                  e.preventDefault();
                  searchModels();
                }}
              >
                <div className="search-field">
                  <Icon name="search" />
                  <input
                    value={search}
                    onChange={(e) => setSearch(e.target.value)}
                    placeholder="Search GGUF models or paste owner/repository…"
                    aria-label="Search Hugging Face models"
                  />
                </div>
                <Button
                  type="submit"
                  icon="search"
                  variant="primary"
                  busy={busy === "search"}
                  disabled={!native || !!busy || !search.trim()}
                >
                  Search models
                </Button>
              </form>
              {!!snapshot?.downloads.length && (
                <Panel
                  title="Downloads"
                  icon="download"
                  action={
                    <Badge
                      tone={activeDownloads.length ? "success" : "neutral"}
                    >
                      {activeDownloads.length} active
                    </Badge>
                  }
                >
                  <div className="panel-body downloads-list">
                    {snapshot?.downloads.map((job) => (
                      <div className="download-row" key={job.id}>
                        <div className="download-top">
                          <strong>{job.file}</strong>
                          <div className="inline-actions">
                            <Badge
                              tone={
                                job.state === "failed" ? "error" : "neutral"
                              }
                            >
                              {job.state}
                            </Badge>
                            {["queued", "downloading", "verifying"].includes(
                              job.state,
                            ) && (
                              <button
                                className="icon-button"
                                aria-label={`Pause ${job.file}`}
                                onClick={() =>
                                  void action(
                                    "cancel-download",
                                    () => api.cancelDownload(job.id),
                                    "Download paused; retrying resumes the partial file",
                                  )
                                }
                              >
                                <Icon name="close" />
                              </button>
                            )}
                          </div>
                        </div>
                        <div className="meter">
                          <i
                            style={{
                              width: `${job.totalBytes ? Math.min(100, (job.downloadedBytes / job.totalBytes) * 100) : 0}%`,
                            }}
                          />
                        </div>
                        <div className="download-meta">
                          <span>
                            {bytes(job.downloadedBytes)} /{" "}
                            {bytes(job.totalBytes)}
                          </span>
                          <span>
                            {job.bytesPerSecond
                              ? `${bytes(job.bytesPerSecond)}/s`
                              : "Verifying / waiting"}
                          </span>
                        </div>
                        {job.error && <p className="form-help">{job.error}</p>}
                        {["failed", "paused"].includes(job.state) && (
                          <div style={{ marginTop: 10 }}>
                            <Button
                              small
                              icon="refresh"
                              disabled={!!busy}
                              onClick={() =>
                                void action(
                                  "retry-download",
                                  () =>
                                    api.startDownload(
                                      job.repo,
                                      job.file,
                                      job.revision,
                                    ),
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
              <div style={{ height: snapshot?.downloads.length ? 22 : 0 }} />
              {catalog === null ? (
                <Panel>
                  <Empty
                    icon="compass"
                    title="Find the right fit for your hardware"
                  >
                    Search by model family, publisher or a complete Hugging Face
                    repository ID.
                  </Empty>
                  <div
                    className="quick-searches"
                    style={{ padding: "0 20px 32px", marginTop: 0 }}
                  >
                    {["Qwen Coder", "DeepSeek GGUF", "Llama GGUF"].map((q) => (
                      <button
                        key={q}
                        onClick={() => {
                          setSearch(q);
                          if (native)
                            void action("search", async () =>
                              setCatalog(await api.searchModels(q)),
                            );
                        }}
                      >
                        {q}
                        <Icon
                          name="arrow"
                          style={{
                            display: "inline",
                            verticalAlign: "middle",
                            width: 11,
                            height: 11,
                            marginLeft: 7,
                          }}
                        />
                      </button>
                    ))}
                  </div>
                </Panel>
              ) : catalog.length ? (
                <>
                  <div className="section-caption">
                    {catalog.length} repositories · GGUF format · Sorted by
                    downloads
                  </div>
                  <div className="discover-grid">
                    {catalog.map((model) => (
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
                          <span>♡ {number(model.likes)}</span>
                        </div>
                        <div className="catalog-card-footer">
                          <span className="tiny">Choose a quantization</span>
                          <Button
                            small
                            icon="chevron"
                            onClick={() => openRepo(model)}
                            disabled={!!busy}
                          >
                            View files
                          </Button>
                        </div>
                      </article>
                    ))}
                  </div>
                </>
              ) : (
                <Panel>
                  <Empty icon="search" title="No matching GGUF repositories">
                    Try the model family name or a complete owner/repository ID.
                  </Empty>
                </Panel>
              )}
              <div className="notice" style={{ marginTop: 22 }}>
                <Icon name="shield" />
                <div>
                  Downloads come directly from Hugging Face at a pinned revision
                  and are checked against the published SHA-256. Model licenses
                  and quality vary by publisher.
                </div>
              </div>
            </>
          )}
          {page === "sessions" && (
            <Sessions
              snapshot={snapshot}
              settings={settings}
              native={native}
              notify={notify}
              onRefresh={refresh}
            />
          )}
          {page === "connections" && (
            <Connections
              port={settings.apiPort}
              modelId={activeModel?.id || exposed[0]?.id}
              contextSize={activeModel?.contextSize || settings.contextSize}
              onCopy={(text) => void copy(text)}
            />
          )}
          {page === "settings" && (
            <>
              <PageHeading
                title="Settings"
                description="A workspace that starts and runs the way you want."
              >
                <Button
                  variant="primary"
                  icon="check"
                  busy={busy === "settings"}
                  disabled={
                    !native ||
                    !!busy ||
                    JSON.stringify(settings) === JSON.stringify(settingsDraft)
                  }
                  onClick={() =>
                    void action(
                      "settings",
                      () => persist(settingsDraft),
                      "Settings saved.",
                    )
                  }
                >
                  Save changes
                </Button>
              </PageHeading>
              <div className="settings-layout">
                {running && (
                  <Notice>
                    Stop the runner before changing inference settings. Desktop
                    startup options can be saved while it runs.
                  </Notice>
                )}
                <Panel title="Startup & desktop" icon="sun">
                  <Setting
                    title="Open Llama Deck at login"
                    description="Launch the desktop app automatically when you sign in to this computer."
                  >
                    <Switch
                      checked={settingsDraft.appAutostart}
                      onChange={() =>
                        setSettingsDraft((s) => ({
                          ...s,
                          appAutostart: !s.appAutostart,
                        }))
                      }
                      label="Open Llama Deck at login"
                      disabled={!native}
                    />
                  </Setting>
                  <Setting
                    title="Start in the system tray"
                    description="Keep the main window hidden when the app starts at login. Opening Llama Deck manually still shows its window."
                  >
                    <Switch
                      checked={settingsDraft.startMinimized}
                      onChange={() =>
                        setSettingsDraft((s) => ({
                          ...s,
                          startMinimized: !s.startMinimized,
                        }))
                      }
                      label="Start in the system tray"
                      disabled={!native}
                    />
                  </Setting>
                  <Setting
                    title="Keep running when the window closes"
                    description="Closing the window leaves the runner available. Use Quit in the tray menu to exit the app."
                  >
                    <Switch
                      checked={settingsDraft.closeToTray}
                      onChange={() =>
                        setSettingsDraft((s) => ({
                          ...s,
                          closeToTray: !s.closeToTray,
                        }))
                      }
                      label="Keep running when window closes"
                      disabled={!native}
                    />
                  </Setting>
                  <Setting
                    title="Start the runner automatically"
                    description="Run inference at login, in the background when opening the app is disabled. Also starts the runner when you open Llama Deck manually."
                  >
                    <Switch
                      checked={settingsDraft.runnerAutostart}
                      onChange={() =>
                        setSettingsDraft((s) => ({
                          ...s,
                          runnerAutostart: !s.runnerAutostart,
                        }))
                      }
                      label="Start runner automatically"
                      disabled={!native}
                    />
                  </Setting>
                </Panel>
                <Panel title="Inference runtime" icon="cpu">
                  <div className="panel-body">
                    <div className="quick-card" style={{ marginBottom: 22 }}>
                      <Icon name="layers" />
                      <div>
                        <h3>Bundled llama.cpp</h3>
                        <p>
                          The app ships with its own runtime. Model weights stay
                          separate from the application and are never included
                          in its release build.
                        </p>
                      </div>
                    </div>
                    <div className="two-col-fields">
                      <Field
                        label="Local API port"
                        help="Available to local clients and SSH tunnels."
                      >
                        <input
                          className="text-input"
                          id="local-api-port"
                          aria-label="Local API port"
                          type="number"
                          min="1024"
                          max="65535"
                          value={settingsDraft.apiPort}
                          onChange={(e) =>
                            setSettingsDraft((s) => ({
                              ...s,
                              apiPort: Number(e.target.value),
                            }))
                          }
                        />
                      </Field>
                      <Field
                        label="Context window"
                        help="A larger context uses more GPU memory."
                      >
                        <select
                          id="context-window"
                          aria-label="Context window"
                          value={settingsDraft.contextSize}
                          onChange={(e) =>
                            setSettingsDraft((s) => ({
                              ...s,
                              contextSize: Number(e.target.value),
                            }))
                          }
                        >
                          {[4096, 8192, 16384, 32768, 65536, 131072].map(
                            (v) => (
                              <option key={v} value={v}>
                                {v.toLocaleString()} tokens
                              </option>
                            ),
                          )}
                        </select>
                      </Field>
                      <Field
                        label="GPU offload layers"
                        help="Use all to offload the full model where supported."
                      >
                        <input
                          id="gpu-offload-layers"
                          aria-label="GPU offload layers"
                          className="text-input"
                          value={settingsDraft.gpuLayers}
                          placeholder="all"
                          onChange={(e) =>
                            setSettingsDraft((s) => ({
                              ...s,
                              gpuLayers: e.target.value,
                            }))
                          }
                        />
                      </Field>
                      <Field
                        label="GPU device"
                        help="Leave empty to use the runtime’s default device."
                      >
                        <input
                          id="gpu-device"
                          aria-label="GPU device"
                          className="text-input"
                          value={settingsDraft.device}
                          placeholder="Automatic"
                          onChange={(e) =>
                            setSettingsDraft((s) => ({
                              ...s,
                              device: e.target.value,
                            }))
                          }
                        />
                      </Field>
                    </div>
                  </div>
                  <Setting
                    title="AMD Vulkan memory workaround"
                    description="Disable host-visible VRAM allocations. Useful on supported Radeon setups with a small PCIe BAR aperture."
                  >
                    <Switch
                      checked={settingsDraft.amdVulkanWorkaround}
                      onChange={() =>
                        setSettingsDraft((s) => ({
                          ...s,
                          amdVulkanWorkaround: !s.amdVulkanWorkaround,
                        }))
                      }
                      label="AMD Vulkan memory workaround"
                      disabled={!native}
                    />
                  </Setting>
                </Panel>
                <Panel title="Downloads" icon="download">
                  <div className="panel-body">
                    <Field
                      label="Model download folder"
                      help="Verified GGUF files are saved here. Add the same folder to the library to expose them."
                    >
                      <div className="form-row">
                        <input
                          id="model-download-folder"
                          aria-label="Model download folder"
                          className="text-input"
                          value={settingsDraft.downloadDirectory}
                          placeholder="Choose a local folder"
                          onChange={(e) =>
                            setSettingsDraft((s) => ({
                              ...s,
                              downloadDirectory: e.target.value,
                            }))
                          }
                        />
                        <Button
                          icon="folder"
                          disabled={!native || !!busy}
                          onClick={() =>
                            void action("download-folder", async () => {
                              const paths = await api.chooseDirectories();
                              if (paths[0])
                                setSettingsDraft((s) => ({
                                  ...s,
                                  downloadDirectory: paths[0],
                                }));
                            })
                          }
                        >
                          Browse
                        </Button>
                      </div>
                    </Field>
                  </div>
                </Panel>
              </div>
            </>
          )}
        </div>
      </main>
      <div className="toast-stack" aria-live="polite">
        {toasts.map((t) => (
          <div key={t.id} className={`toast ${t.error ? "error" : ""}`}>
            <Icon name={t.error ? "alert" : "check"} />
            <span>{t.text}</span>
            <button
              aria-label="Dismiss notification"
              onClick={() => setToasts((v) => v.filter((x) => x.id !== t.id))}
            >
              <Icon name="close" style={{ width: 12, height: 12 }} />
            </button>
          </div>
        ))}
      </div>
      {repository && (
        <Modal
          title="Choose a GGUF file"
          description={repository.id}
          onClose={() => {
            if (busy !== "download") setRepository(null);
          }}
          footer={
            <>
              <Button
                onClick={() => setRepository(null)}
                disabled={busy === "download"}
              >
                Cancel
              </Button>
              <Button
                variant="primary"
                icon="download"
                busy={busy === "download"}
                disabled={!selectedFile || !!busy}
                onClick={startDownload}
              >
                Download model
              </Button>
            </>
          }
        >
          {repoError ? (
            <Notice tone="warning" icon="alert">
              {repoError}
            </Notice>
          ) : hubFiles === null ? (
            <Empty icon="download" title="Reading the repository…">
              <span className="spinner" />
            </Empty>
          ) : hubFiles.length ? (
            <>
              <p className="section-caption">
                Q4_K_M is a useful starting point for size and quality. Allow
                extra GPU memory for context and runtime buffers.
              </p>
              <div className="file-options">
                {hubFiles.map((file) => (
                  <label
                    key={file.name}
                    className={`file-option ${selectedFile === file.name ? "selected" : ""}`}
                    title={file.unsupportedReason || undefined}
                  >
                    <input
                      type="radio"
                      name="gguf-file"
                      value={file.name}
                      checked={selectedFile === file.name}
                      onChange={() => setSelectedFile(file.name)}
                      disabled={
                        file.isAuxiliary ||
                        !!file.unsupportedReason ||
                        !file.sha256
                      }
                    />
                    <div className="file-copy">
                      <strong>{file.name}</strong>
                      <p>
                        {bytes(file.sizeBytes)}
                        {file.unsupportedReason
                          ? ` · ${file.unsupportedReason}`
                          : file.isAuxiliary
                            ? " · Auxiliary file"
                            : ""}
                        {!file.sha256 ? " · No published SHA-256" : ""}
                      </p>
                    </div>
                    {file.name.includes("Q4_K_M") && !file.isAuxiliary && (
                      <Badge>Q4_K_M</Badge>
                    )}
                  </label>
                ))}
              </div>
              <p className="form-help" style={{ marginTop: 14 }}>
                Saved in{" "}
                {settings.downloadDirectory || "your selected download folder"}.
                A large file download can continue while you use other pages.
              </p>
            </>
          ) : (
            <Empty icon="file" title="No GGUF files found">
              This repository may contain model weights in a different format.
            </Empty>
          )}
        </Modal>
      )}
      {detail && (
        <Modal
          title={detail.name}
          description="Local model details"
          onClose={() => setDetail(null)}
          footer={<Button onClick={() => setDetail(null)}>Done</Button>}
        >
          <dl className="model-detail-grid">
            <div>
              <dt>Quantization</dt>
              <dd>{detail.quantization || "Not available"}</dd>
            </div>
            <div>
              <dt>File size</dt>
              <dd>{bytes(detail.sizeBytes)}</dd>
            </div>
            <div>
              <dt>Architecture</dt>
              <dd>{detail.architecture || "Not available"}</dd>
            </div>
            <div>
              <dt>Model context maximum</dt>
              <dd>
                {detail.contextLength
                  ? `${number(detail.contextLength)} tokens`
                  : "Not available"}
              </dd>
            </div>
            <div className="wide">
              <dt>API model ID</dt>
              <dd>{detail.id}</dd>
            </div>
            <div className="wide">
              <dt>File location</dt>
              <dd>{detail.path}</dd>
            </div>
            <div className="wide">
              <dt>Role</dt>
              <dd>
                {detail.isAuxiliary
                  ? "Auxiliary file — not exposed as a standalone model"
                  : "Inference model"}
              </dd>
            </div>
          </dl>
          <p className="form-help" style={{ marginTop: 22 }}>
            The allocated context is set in Settings. The architecture’s
            advertised maximum does not describe the memory available on this
            computer.
          </p>
        </Modal>
      )}
    </div>
  );
}
function Meter({
  label,
  value,
  right,
}: {
  label: string;
  value: number | null | undefined;
  right: string;
}) {
  return (
    <div>
      <div className="meter-line">
        <span>{label}</span>
        <strong>{right}</strong>
      </div>
      <div className="meter">
        <i
          style={{
            width: `${Math.min(100, Math.max(0, value || 0))}%`,
            opacity: value == null ? 0 : 1,
          }}
        />
      </div>
    </div>
  );
}
function Setting({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children: React.ReactNode;
}) {
  return (
    <div className="setting-row">
      <div className="setting-copy">
        <h3>{title}</h3>
        <p>{description}</p>
      </div>
      {children}
    </div>
  );
}
function Field({
  label,
  help,
  children,
}: {
  label: string;
  help: string;
  children: React.ReactNode;
}) {
  return (
    <div className="form-field">
      <label htmlFor={label.toLowerCase().replaceAll(" ", "-")}>{label}</label>
      {children}
      <p className="form-help">{help}</p>
    </div>
  );
}
