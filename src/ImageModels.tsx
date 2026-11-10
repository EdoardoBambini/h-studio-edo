import { useEffect, useState } from "react";
import { api } from "./lib/bridge";
import type { DownloadJob, ImageCatalogEntry, ImageDownloadOption } from "./lib/types";
import { Icon } from "./icons";
import { Badge, Button, Empty, Modal, Notice, bytes } from "./ui";
import { Spinner } from "./Spinner";

const componentNames: Record<string, string> = {
  model: "Model", vae: "VAE", clipL: "CLIP-L", clipG: "CLIP-G", t5xxl: "T5-XXL", textEncoder: "Text encoder",
};

function Components({components}: {components: ImageCatalogEntry["components"]}) {
  return <div className="model-download-auxiliaries">
    {components.map(component => <div className="setting-row" key={component.kind}>
      <div><strong>{componentNames[component.kind] || component.kind}</strong><p className="form-help">{component.name}</p></div>
      <span>{bytes(component.sizeBytes)}</span>
    </div>)}
  </div>;
}

export function InstalledImageModels({query, installed, review, onReview, runtimeReady, onRefresh, onNotify}: {
  query: string;
  installed: ImageCatalogEntry[];
  review: ImageCatalogEntry | null;
  onReview: (entry: ImageCatalogEntry | null) => void;
  runtimeReady: boolean;
  onRefresh: () => Promise<void>;
  onNotify: (message: string, error?: boolean) => void;
}) {
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [busy, setBusy] = useState(false);
  const term = query.trim().toLowerCase();
  const results = installed.filter(entry => [entry.name, entry.family, entry.repo,
    "image generation", entry.supportsEdit ? "image editing" : ""].some(value => value.toLowerCase().includes(term)));
  const remove = async (entry: ImageCatalogEntry) => {
    setBusy(true);
    try {
      await api.removeImageModel(entry.id);
      setConfirmRemove(false);
      onReview(null);
      await onRefresh();
    } catch (error) { onNotify(String(error), true); }
    finally { setBusy(false); }
  };
  return <>
    {!!results.length && <section>
      <div className="catalog-section-heading"><h2>Image models on this computer</h2></div>
      <div className="unified-model-grid marketplace-models">
        {results.map(entry => <button type="button" className="unified-model" key={entry.id} onClick={() => onReview(entry)}>
          <div className="unified-model-icon"><Icon name="image" /></div>
          <div className="unified-model-copy"><h3 className="unified-model-title">{entry.name}</h3>
            <p>{entry.repairNeeded ? "Needs a new download" : entry.supportsEdit ? "Generate and edit images" : "Generate images"} · {bytes(entry.sizeBytes)}</p>
          </div>
        </button>)}
      </div>
    </section>}
    {review && (confirmRemove ? <Modal title={`Delete ${review.name}?`} onClose={() => { if (!busy) setConfirmRemove(false); }} footer={<>
      <Button disabled={busy} onClick={() => setConfirmRemove(false)}>Cancel</Button>
      <Button variant="danger" busy={busy} onClick={() => void remove(review)}>Delete model</Button>
    </>}><p>Delete the downloaded model files from this computer. You can download the model again from Models.</p></Modal>
    : <Modal title={review.name} description={review.description} onClose={() => onReview(null)} footer={<>
      <Button icon="trash" variant="danger" onClick={() => setConfirmRemove(true)}>Delete model</Button>
      <Button onClick={() => onReview(null)}>Close</Button>
    </>}>
      <Components components={review.components} />
      {review.license && <p className="form-help">License · {review.license}</p>}
      {review.repairNeeded
        ? <Notice tone="warning" icon="alert">The model files changed after verification. Delete the package and download it again from Models.</Notice>
        : <p className="form-help">{runtimeReady ? "Select this model in hChat to generate an image." : "The image generation runtime is unavailable in this build."}</p>}
    </Modal>)}
  </>;
}

export function ImageDownloadDialog({repo, installed, runtimeReady, downloads, downloadBlock, onClose, onRefresh, onNotify}: {
  repo: string;
  installed: ImageCatalogEntry[];
  runtimeReady: boolean;
  downloads: DownloadJob[];
  downloadBlock?: string;
  onClose: () => void;
  onRefresh: () => Promise<void>;
  onNotify: (message: string, error?: boolean) => void;
}) {
  const [options, setOptions] = useState<ImageDownloadOption[] | null>(null);
  const [selectedFile, setSelectedFile] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let current = true;
    void api.imageModelOptions(repo).then(items => {
      if (!current) return;
      setOptions(items);
      setSelectedFile(items.find(item => !item.reason)?.file || items[0]?.file || "");
    }, error => { if (current) setError(String(error)); });
    return () => { current = false; };
  }, [repo]);
  const selected = options?.find(item => item.file === selectedFile);
  const present = (item: ImageDownloadOption) => installed.some(model => model.id === item.id && !model.repairNeeded);
  const damaged = (item: ImageDownloadOption) => installed.some(model => model.id === item.id && model.repairNeeded);
  const queued = (item: ImageDownloadOption) => downloads.some(job => job.marketplaceSourceId === "hstudio-images"
    && job.repo === item.repo && job.file === item.file && job.revision === item.revision
    && !["completed", "cancelled"].includes(job.state));
  const block = downloadBlock || (!runtimeReady ? "The image generation runtime is unavailable in this build." : undefined)
    || selected?.reason || (selected && present(selected) ? "Already downloaded." : undefined)
    || (selected && damaged(selected) ? "Delete the existing package from Models to download it again." : undefined)
    || (selected && queued(selected) ? "Manage this package in Downloads." : undefined);
  const download = async (item: ImageDownloadOption) => {
    setBusy(true);
    try {
      await api.startImageModelDownload(repo, item.file, item.revision, item.id);
      onClose();
      await onRefresh();
    } catch (error) { onNotify(String(error), true); }
    finally { setBusy(false); }
  };
  return <Modal title={repo} description="Choose an image model file. Required components download together." onClose={() => { if (!busy) onClose(); }}
    footer={<>
      <Button disabled={busy} onClick={onClose}>Close</Button>
      <Button variant="primary" icon="download" busy={busy} disabled={!selected || !!block} disabledReason={block || undefined}
        onClick={() => { if (selected) void download(selected); }}>
        {selected && present(selected) ? "Downloaded" : selected && damaged(selected) ? "Needs a new download" : selected && queued(selected) ? "In downloads"
          : selected && !selected.reason ? `Download · ${bytes(selected.sizeBytes)}` : "Download"}
      </Button>
    </>}>
    {error ? <Notice tone="warning" icon="alert">{error}</Notice> : options === null
      ? <p className="header-inspection-status" role="status"><Spinner /> Checking model files…</p>
      : options.length === 0 ? <Empty icon="image" title="No verifiable image model files">
        A downloadable package needs supported weights with published file sizes and SHA-256 checksums.
      </Empty>
      : <>
        <div className="file-options">
          {options.map(item => <label className={`file-option discovery-file ${selectedFile === item.file ? "selected" : ""}`} key={item.file}>
            <input type="radio" name="image-model-file" checked={selectedFile === item.file} onChange={() => setSelectedFile(item.file)} />
            <div className="file-copy"><strong>{item.file}</strong>
              <p>{item.reason || `${item.supportsEdit ? "Generate and edit images" : "Generate images"} · ${bytes(item.sizeBytes)}`}</p>
              {present(item) && <Badge tone="success">Downloaded</Badge>}
              {damaged(item) && <Badge tone="warning">Needs a new download</Badge>}
            </div>
          </label>)}
        </div>
        {selected && !selected.reason && <Components components={selected.components} />}
      </>}
  </Modal>;
}
