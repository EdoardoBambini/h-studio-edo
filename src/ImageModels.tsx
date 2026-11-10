import { useEffect, useState } from "react";
import { api } from "./lib/bridge";
import { estimateImageMemory } from "./lib/imageMemory";
import type { AppSnapshot, DownloadJob, ImageBackend, ImageCatalogEntry, ImageDownloadOption, ImageDownloadPackage, Settings } from "./lib/types";
import { Icon } from "./icons";
import { Badge, Button, Empty, Modal, Notice, Select, bytes } from "./ui";
import { Spinner } from "./Spinner";
import { Disclosure } from "./Disclosure";
import { DownloadFitBadge, MemoryEstimateCapacity, MemoryEstimateValues, ModelDownloadFile, ModelMemoryEstimate, memoryBytes } from "./ModelDownload";

const componentNames: Record<string, string> = {
  model: "Model", vae: "VAE", clipL: "CLIP-L", clipG: "CLIP-G", t5xxl: "T5-XXL", textEncoder: "Text encoder",
};

function Components({components}: {components: ImageCatalogEntry["components"]}) {
  return <>
    {components.map(component => <div className="setting-row" key={component.kind}>
      <div><strong>{componentNames[component.kind] || component.kind}</strong><p className="form-help" title={component.file}>{component.name}</p></div>
      <span>{bytes(component.sizeBytes)}</span>
    </div>)}
  </>;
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
      <div className="model-download-auxiliaries"><Components components={review.components} /></div>
      {review.license && <p className="form-help">License · {review.license}</p>}
      {review.repairNeeded
        ? <Notice tone="warning" icon="alert">The model files changed after verification. Delete the package and download it again from Models.</Notice>
        : <p className="form-help">{runtimeReady ? "Select this model in hChat to generate an image." : "The image generation runtime is unavailable in this build."}</p>}
    </Modal>)}
  </>;
}

function packageLabel(pack: ImageDownloadPackage, choices: ImageDownloadPackage[]) {
  const path = (component: ImageCatalogEntry["components"][number] | undefined) => component?.file || component?.name;
  return pack.components.filter(component => choices.some(choice =>
    path(choice.components.find(item => item.kind === component.kind)) !== path(component),
  )).map(component => `${componentNames[component.kind] || component.kind} · ${path(component)}`).join(" / ");
}

export function ImageDownloadDialog({repo, installed, runtimeReady, downloads, settings, system, backends, gpuCount,
  downloadBlock, onClose, onRefresh, onNotify}: {
  repo: string;
  installed: ImageCatalogEntry[];
  runtimeReady: boolean;
  downloads: DownloadJob[];
  settings: Settings;
  system: AppSnapshot["system"] | null;
  backends?: ImageBackend[];
  gpuCount?: number | null;
  downloadBlock?: string;
  onClose: () => void;
  onRefresh: () => Promise<void>;
  onNotify: (message: string, error?: boolean) => void;
}) {
  const [options, setOptions] = useState<ImageDownloadOption[] | null>(null);
  const [selectedFile, setSelectedFile] = useState("");
  const [packageIds, setPackageIds] = useState<Record<string, string>>({});
  const [resolution, setResolution] = useState<number | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let current = true;
    void api.imageModelOptions(repo).then(items => {
      if (!current) return;
      setOptions(items);
      setSelectedFile(items.find(item => !item.reason && !item.packages?.length)?.file
        || items.find(item => !item.reason)?.file || items[0]?.file || "");
    }, error => { if (current) setError(String(error)); });
    return () => { current = false; };
  }, [repo]);
  const selected = options?.find(item => item.file === selectedFile);
  const packageFor = (item: ImageDownloadOption) => item.packages?.length
    ? item.packages.find(pack => pack.id === packageIds[item.file]) : item;
  const selectedPackage = selected && packageFor(selected);
  const choices = selected?.packages || [];
  const requiresChoice = choices.length > 0;
  const showComponents = !!selectedPackage && !selected?.reason && selectedPackage.components.length > 1;
  const present = (id: string) => installed.some(model => model.id === id && !model.repairNeeded);
  const damaged = (id: string) => installed.some(model => model.id === id && model.repairNeeded);
  const queued = (id: string) => downloads.some(job => job.marketplaceSourceId === "hstudio-images"
    && job.sha256 === id
    && !["completed", "cancelled"].includes(job.state));
  const block = downloadBlock || selected?.reason || (requiresChoice && !selectedPackage ? "Choose the required files." : undefined)
    || (selectedPackage && present(selectedPackage.id) ? "Already downloaded." : undefined)
    || (selectedPackage && damaged(selectedPackage.id) ? "Delete the existing package from Models to download it again." : undefined)
    || (selectedPackage && queued(selectedPackage.id) ? "Manage this package in Downloads." : undefined);
  const estimate = (item: ImageDownloadOption, pack: ImageDownloadPackage) =>
    estimateImageMemory({...item, ...pack}, {
      hardware: system,
      backends,
      device: settings.device,
      protection: settings,
      vulkanDeviceCount: gpuCount ?? undefined,
      resolution: resolution === null ? undefined : {width: resolution, height: resolution},
    });
  const selectedEstimate = selected && selectedPackage && !selected.reason ? estimate(selected, selectedPackage) : null;
  const download = async (item: ImageDownloadOption, pack: ImageDownloadPackage) => {
    setBusy(true);
    try {
      await api.startImageModelDownload(repo, item.file, item.revision, pack.id);
      onClose();
      await onRefresh();
    } catch (error) { onNotify(String(error), true); }
    finally { setBusy(false); }
  };
  return <Modal title={repo} description="Choose a model and review its required files." onClose={() => { if (!busy) onClose(); }}
    footer={<>
      <Button disabled={busy} onClick={onClose}>Close</Button>
      <Button variant="primary" icon="download" busy={busy} disabled={!selectedPackage || !!block} disabledReason={block || undefined}
        onClick={() => { if (selected && selectedPackage) void download(selected, selectedPackage); }}>
        {selectedPackage && present(selectedPackage.id) ? "Downloaded" : selectedPackage && damaged(selectedPackage.id) ? "Needs a new download"
          : selectedPackage && queued(selectedPackage.id) ? "In downloads" : "Download model"}
      </Button>
    </>}>
    {error ? <Notice tone="warning" icon="alert">{error}</Notice> : options === null
      ? <Empty icon="download" title="Reading the repository…"><Spinner /></Empty>
      : options.length === 0 ? <Empty icon="image" title="No verifiable image model files">
        A downloadable package needs supported weights with published file sizes and SHA-256 checksums.
      </Empty>
      : <>
        <p className="section-caption">File sizes are disk sizes. Required components download together. The memory estimate includes the package weights and the buffers used to generate an image.</p>
        {!runtimeReady && <Notice tone="warning" icon="info">The image runtime is unavailable. You can download model files for later use.</Notice>}
        <div className="file-options">
          {options.map(item => {
            const pack = packageFor(item);
            const fit = pack && !item.reason ? estimate(item, pack) : null;
            const count = pack?.components.length || 0;
            return <ModelDownloadFile key={item.file} group="image-model-file" file={item.file}
              selected={selectedFile === item.file} unavailable={!!item.reason} disabled={busy}
              onSelect={() => { setSelectedFile(item.file); setResolution(null); }}
              detail={[`On disk · ${bytes(pack?.sizeBytes ?? item.sizeBytes)}`, count > 1 ? `${count} files` : null,
                item.family, item.supportsEdit ? "Image editing" : null].filter(Boolean).join(" · ")}>
              {pack && present(pack.id) && <Badge tone="success">Downloaded</Badge>}
              {pack && damaged(pack.id) && <Badge tone="warning">Needs a new download</Badge>}
              {pack && queued(pack.id) && <Badge tone="neutral">In downloads</Badge>}
              {fit ? <DownloadFitBadge {...fit} /> : <DownloadFitBadge tone="warning"
                label={item.reason ? "Unavailable" : "Choose required files"} reason={item.reason || "Select a verified component combination."} />}
            </ModelDownloadFile>;
          })}
        </div>
        {selected && (requiresChoice || showComponents) && <section className="model-download-auxiliaries" aria-label="Required files">
          {requiresChoice && <div className="model-download-auxiliary">
            <label htmlFor="image-package">Required files</label>
            <Select id="image-package" aria-label="Required files" disabled={busy} value={selectedPackage?.id || ""}
              onChange={event => setPackageIds(previous => ({...previous, [selected.file]: event.target.value}))}>
              <option value="">Choose compatible files</option>
              {choices.map(pack => <option key={pack.id} value={pack.id}>{packageLabel(pack, choices)} · {bytes(pack.sizeBytes)}</option>)}
            </Select>
          </div>}
          {showComponents && <Components components={selectedPackage.components} />}
          {selectedPackage && <p className="form-help model-download-auxiliary-total">Download size <strong>{bytes(selectedPackage.sizeBytes)}</strong></p>}
        </section>}
        {selected?.reason && <ModelMemoryEstimate title="File compatibility"><p>{selected.reason}</p></ModelMemoryEstimate>}
        {selectedEstimate && <ModelMemoryEstimate description={selectedEstimate.width && selectedEstimate.height
          ? `${selectedEstimate.width} × ${selectedEstimate.height} pixels · stable-diffusion.cpp` : "stable-diffusion.cpp"}
          controls={<div className="estimate-context">
            <label htmlFor="estimate-image-resolution">Resolution for estimate</label>
            <Select id="estimate-image-resolution" aria-label="Resolution for estimate" aria-describedby="estimate-image-resolution-help"
              value={resolution ?? ""} onChange={event => setResolution(event.target.value ? Number(event.target.value) : null)}>
              <option value="">Model default</option>
              {[512, 768, 1024, 1536].map(size => <option key={size} value={size}>{size} × {size}</option>)}
            </Select>
            <span id="estimate-image-resolution-help">Applies only to the memory estimate.</span>
          </div>}>
          <MemoryEstimateValues rows={[
            {label: "Encoded weights", description: selectedEstimate.weightsSource === "tensor-data" ? "tensor data" : "disk size proxy",
              value: memoryBytes(selectedEstimate.weightsBytes)},
            {label: "Working buffers", description: "denoising and decoding", value: memoryBytes(selectedEstimate.workspaceBytes)},
            {label: "Engine admission budget", description: "memory protection check", value: memoryBytes(selectedEstimate.admissionBytes)},
          ]} total={selectedEstimate.estimatedBytes === null ? "Incomplete" : memoryBytes(selectedEstimate.estimatedBytes)} />
          <Badge tone={selectedEstimate.tone}>{selectedEstimate.label}</Badge>
          <MemoryEstimateCapacity {...selectedEstimate} />
          <Disclosure className="fit-explanation" summary="Calculation and limitations"><p>{selectedEstimate.reason}</p></Disclosure>
        </ModelMemoryEstimate>}
        <p className="form-help model-download-auxiliary-status">Destination · {settings.downloadDirectory || "the configured download folder"}</p>
      </>}
  </Modal>;
}
