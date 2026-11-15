import { useEffect, useRef, useState } from "react";
import { Icon } from "./icons";
import { Spinner } from "./Spinner";
import { api } from "./lib/bridge";
import type { DownloadJob } from "./lib/types";
import { Button, Tooltip, bytes, transferRate } from "./ui";
import { removeAppTransfer, useAppTransfers } from "./lib/transfers";
import { isActiveDownload as active, downloadPhase, overallDownloadProgress, remainingDownloadTime } from "./lib/downloadProgress";
import "./download-panel.css";

export function DownloadPanel({
  downloads,
  ready,
  error,
  native,
  onNotify,
  onRefresh,
}: {
  downloads: DownloadJob[];
  ready: boolean;
  error?: string | null;
  native: boolean;
  onNotify: (message: string, error?: boolean) => void;
  onRefresh: () => Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const transfers = useAppTransfers();
  const [pending, setPending] = useState<Record<string, boolean>>({});
  const pendingRef = useRef(new Set<string>());
  const [removing, setRemoving] = useState<Record<string, number>>({});
  const [dismissed, setDismissed] = useState(() => new Set<string>());
  const states = useRef(new Map<string, string>());
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let started = false;
    for (const job of downloads) {
      const previous = states.current.get(job.id);
      if (active(job.state) && (!previous || !active(previous))) started = true;
      states.current.set(job.id, job.state);
    }
    if (started) setOpen(true);
  }, [downloads]);
  useEffect(() => {
    let started = false;
    for (const item of transfers) {
      const previous = states.current.get(`transfer:${item.id}`);
      if (active(item.state) && (!previous || !active(previous))) started = true;
      states.current.set(`transfer:${item.id}`, item.state);
    }
    if (started) setOpen(true);
  }, [transfers]);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Node && !host.current?.contains(event.target))
        setOpen(false);
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setOpen(false);
        host.current
          ?.querySelector<HTMLButtonElement>(".downloads-toggle")
          ?.focus();
      }
    };
    document.addEventListener("pointerdown", outside);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", outside);
      document.removeEventListener("keydown", key);
    };
  }, [open]);
  const operate = async (job: DownloadJob) => {
    if (pendingRef.current.has(job.id)) return;
    pendingRef.current.add(job.id);
    setPending((value) => ({ ...value, [job.id]: true }));
    try {
      if (active(job.state)) await api.cancelDownload(job.id);
      else await api.resumeDownload(job.id);
      await onRefresh();
    } catch (error) {
      onNotify(String(error), true);
    } finally {
      pendingRef.current.delete(job.id);
      setPending((value) => ({ ...value, [job.id]: false }));
    }
  };
  const remove = async (job: DownloadJob) => {
    if (pendingRef.current.has(job.id)) return;
    pendingRef.current.add(job.id);
    setRemoving(value => ({...value, [job.id]: 0}));
    try {
      // Paint the existing card before starting filesystem work.
      await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
      await api.removeDownload(job.id, ({completedFiles, totalFiles}) => {
        setRemoving(value => ({...value, [job.id]: totalFiles ? completedFiles / totalFiles * 100 : 100}));
      });
      setDismissed(value => new Set(value).add(job.id));
      await onRefresh();
    } catch (failure) {
      onNotify(String(failure), true);
      await onRefresh().catch(() => {});
    } finally {
      pendingRef.current.delete(job.id);
      setRemoving(value => { const next = {...value}; delete next[job.id]; return next; });
    }
  };
  const visibleDownloads = downloads.filter(job => !dismissed.has(job.id));
  const count =
    visibleDownloads.filter((job) => active(job.state)).length +
    transfers.filter((job) => active(job.state)).length;
  const progress = overallDownloadProgress(visibleDownloads, transfers);
  const jobs = [...visibleDownloads].reverse();
  return (
    <div className="downloads-control" ref={host}>
      <Tooltip content={count ? `Downloads · ${count} active` : "Downloads"}>
        <button
          className="icon-button downloads-toggle"
          aria-label="Downloads"
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-controls="app-downloads"
          onClick={() => setOpen((value) => !value)}
        >
          <Icon name="download" />
          {count > 0 && <span className="downloads-count">{count}</span>}
          {count > 0 && (
            <span className={`downloads-progress${progress !== null ? "" : " is-indeterminate"}`}
              role="progressbar" aria-label="Download progress" aria-valuemin={0} aria-valuemax={100}
              aria-valuenow={progress !== null ? progress : undefined}>
              <span style={{width: progress !== null ? `${progress}%` : undefined}} />
            </span>
          )}
        </button>
      </Tooltip>
      {open && (
        <section
          id="app-downloads"
          className="surface-popover downloads-popover"
          role="dialog"
          aria-label="Downloads"
        >
          <header>
            <h2>Downloads</h2>
            <button
              className="icon-button"
              aria-label="Close downloads"
              onClick={() => setOpen(false)}
            >
              <Icon name="close" />
            </button>
          </header>
          <div className="downloads-popover-scroll">
            {!ready && (
              <p className="downloads-empty">
                <Spinner />
                Restoring downloads…
              </p>
            )}
            {error && (
              <p className="download-failure" role="status">
                {error}
              </p>
            )}
            {ready && !error && !jobs.length && !transfers.length && (
              <p className="downloads-empty">No downloads yet.</p>
            )}
            {[...transfers].reverse().map((job) => (
              <article className="compact-download" key={`transfer:${job.id}`}>
                <div className="compact-download-name">
                  <Icon name={job.kind === "plugin" ? "plug" : "file"} />
                  <strong>{job.label}</strong>
                  {active(job.state) ? (
                    <Spinner />
                  ) : (
                    <Icon
                      name={job.state === "completed" ? "check" : "alert"}
                    />
                  )}
                  {!active(job.state) && <Button small icon="close"
                    ariaLabel={`Remove ${job.label} from downloads`} title="Remove from list"
                    onClick={() => removeAppTransfer(job.id)} />}
                </div>
                {active(job.state) && (
                  <div className={`meter${typeof job.progress === "number" ? "" : " is-indeterminate"}`}
                    role="progressbar" aria-label={`${job.label} installation`}
                    aria-valuemin={0} aria-valuemax={100}
                    aria-valuenow={typeof job.progress === "number" ? Math.min(100, Math.max(0, job.progress)) : undefined}>
                    <i
                      style={{
                        width: typeof job.progress === "number" ? `${Math.min(100, Math.max(0, job.progress))}%` : undefined,
                      }}
                    />
                  </div>
                )}
                <p
                  className={
                    job.state === "failed"
                      ? "download-failure"
                      : "compact-download-meta"
                  }
                >
                  {job.message ||
                    {
                      downloading: "Downloading…",
                      installing: "Installing…",
                      checking: "Checking connection…",
                      completed: "Completed",
                      failed: "Installation failed",
                    }[job.state]}
                </p>
              </article>
            ))}
            {jobs.map((job) => {
              const cleaning = removing[job.id] !== undefined || job.state === "removing";
              const cleaningPartial = cleaning && job.state !== "completed";
              const verifying = job.state === "verifying";
              const progressing = verifying || job.state === "downloading";
              const component = progressing && (job.component?.count ?? 0) > 1 ? job.component : undefined;
              const componentCount = component ? ` (${component.index}/${component.count})` : "";
              const phase = downloadPhase(job);
              const percent = phase && phase.totalBytes > 0
                ? Math.min(progressing ? 99 : 100, Math.max(0, 100 * phase.processedBytes / phase.totalBytes))
                : null;
              const eta = !cleaning && progressing && phase
                ? remainingDownloadTime(phase.processedBytes, phase.totalBytes, phase.bytesPerSecond)
                : null;
              const indeterminate = !cleaning && progressing && percent === null;
              return <article className="compact-download" key={job.id}>
                <div className="compact-download-name">
                  <Icon name="model" />
                  <strong title={job.file}>{job.file}</strong>
                  {cleaning ? null : job.state === "completed" ? (
                    <Icon name="check" />
                  ) : (
                    <Button
                      small
                      icon={active(job.state) ? "stop" : "play"}
                      ariaLabel={`${active(job.state) ? "Pause" : "Resume"} ${job.file}`}
                      title={
                        active(job.state) ? "Pause download" : "Resume download"
                      }
                      busy={!!pending[job.id]}
                      disabled={!native || !ready || !!error}
                      onClick={() => void operate(job)}
                    />
                  )}
                  {(!active(job.state) || cleaning) && <Button small icon="close"
                    ariaLabel={`Remove ${job.file} from downloads`}
                    title={job.state === "completed" ? "Remove from list" : "Remove download and partial files"}
                    busy={cleaning} disabled={cleaning || !!pending[job.id] || !native || !ready || !!error}
                    onClick={() => void remove(job)} />}
                </div>
                <div className={`meter${indeterminate ? " is-indeterminate" : ""}`}
                  role={cleaningPartial || progressing ? "progressbar" : undefined}
                  aria-label={cleaningPartial ? `Cleaning up ${job.file}` : progressing ? `${verifying ? "Verifying SHA-256 for" : "Downloading"} ${component?.file ?? job.file}` : undefined}
                  aria-valuenow={cleaningPartial ? removing[job.id] || 0 : progressing && percent !== null ? Math.floor(percent) : undefined}>
                  <i style={indeterminate ? undefined : {width: `${cleaningPartial ? removing[job.id] || 0 : percent ?? 0}%`}} />
                </div>
                <div className="compact-download-meta">
                  <span className="compact-download-phase" title={component?.file}>
                    {cleaning ? job.state === "completed" ? "Removing…" : "Cleaning up…" : job.state === "verifying"
                      ? `Verifying SHA-256${componentCount}`
                      : job.state === "completed"
                        ? "Completed"
                        : job.state === "paused"
                          ? "Paused"
                          : job.state === "failed"
                            ? "Failed"
                            : component ? `Downloading${componentCount}` : `${bytes(job.downloadedBytes)} / ${bytes(job.totalBytes)}`}
                  </span>
                  <span className="compact-download-progress-label">
                    {cleaningPartial ? `${Math.round(removing[job.id] || 0)}%` : !cleaning && [
                      progressing && percent !== null ? `${Math.floor(percent)}%` : null,
                      !verifying && job.bytesPerSecond ? transferRate(job.bytesPerSecond) : null,
                      eta,
                    ].filter(Boolean).join(" · ")}
                  </span>
                </div>
                {job.error && !cleaning && <p className="download-failure">{job.error}</p>}
              </article>;
            })}
          </div>
        </section>
      )}
    </div>
  );
}
