import { useEffect, useState } from "react";
import { api } from "./lib/bridge";
import { estimateImageMemory } from "./lib/imageMemory";
import type { AppSnapshot, DownloadJob, ImageBackend, ImageCatalogEntry, ImageDownloadOption, ImageDownloadPackage, Settings } from "./lib/types";
import { Badge, Button, Empty, Modal, Notice, Select, bytes } from "./ui";
import { Spinner } from "./Spinner";
import { Disclosure } from "./Disclosure";
import { DownloadFitBadge, MemoryEstimateCapacity, MemoryEstimateValues, ModelDownloadFile, ModelMemoryEstimate, memoryBytes } from "./ModelDownload";
import { imageModelCapabilities, ModelCapabilityList, ModelSubtitle } from "./ModelCapabilities";
import { quantization } from "./lib/discovery";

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

function imageModelFormat(file: string) {
  return file.toLowerCase().endsWith(".gguf") ? "GGUF" : "Safetensors";
}

export function imageModelDetails(model: Pick<ImageCatalogEntry, "file" | "sizeBytes"> & {family?: string | null}) {
  return [quantization(model.file) || imageModelFormat(model.file), bytes(model.sizeBytes), model.family].filter(Boolean).join(" · ");
}

export function InstalledImageModelDialog({model, initiallyDeleting = false, profileNames, deleteReason, onClose, runtimeReady, onRefresh, onNotify}: {
  model: ImageCatalogEntry;
  initiallyDeleting?: boolean;
  profileNames: string[];
  deleteReason?: string;
  onClose: () => void;
  runtimeReady: boolean;
  onRefresh: () => Promise<void>;
  onNotify: (message: string, error?: boolean) => void;
}) {
  const [confirmRemove, setConfirmRemove] = useState(initiallyDeleting);
  const [busy, setBusy] = useState(false);
  const closeDelete = () => {
    if (busy) return;
    if (initiallyDeleting) onClose();
    else setConfirmRemove(false);
  };
  const remove = async () => {
    if (busy || deleteReason) return;
    setBusy(true);
    try {
      await api.removeImageModel(model.id);
      onClose();
      await onRefresh();
    } catch (error) { onNotify(String(error), true); }
    finally { setBusy(false); }
  };
  return confirmRemove ? <Modal title={`Delete ${model.name}?`} onClose={closeDelete} footer={<>
      <Button disabled={busy} onClick={closeDelete}>Cancel</Button>
      <Button variant="danger" icon="trash" busy={busy} disabled={!!deleteReason} disabledReason={deleteReason} onClick={() => void remove()}>Delete permanently</Button>
    </>}><p>Delete the downloaded model files and their saved configurations from this computer. You can download the model again from Models.</p></Modal>
    : <Modal title={model.name} description="Model metadata" onClose={onClose}
      headerDetails={<ModelCapabilityList capabilities={imageModelCapabilities(model.supportsEdit)} labels />} footer={<>
      <Button icon="trash" variant="danger" disabled={!!deleteReason} disabledReason={deleteReason} onClick={() => setConfirmRemove(true)}>Delete model</Button>
      <Button onClick={onClose}>Done</Button>
    </>}>
      <dl className="model-detail-grid">
        <div><dt>Architecture</dt><dd>{model.family}</dd></div>
        <div><dt>Size</dt><dd>{bytes(model.sizeBytes)}</dd></div>
        <div><dt>Format</dt><dd>{imageModelFormat(model.file)}</dd></div>
        <div><dt>Quantization</dt><dd>{quantization(model.file) || "Not available"}</dd></div>
        {!!model.width && !!model.height && <div><dt>Default resolution</dt><dd>{model.width} × {model.height}</dd></div>}
        <div><dt>Repository</dt><dd>{model.repo}</dd></div>
        <div><dt>License</dt><dd>{model.license || "Not available"}</dd></div>
        <div className="wide"><dt>API names</dt><dd>{profileNames.join(", ") || "None"}</dd></div>
      </dl>
      <div className="surface-inset model-download-auxiliaries"><Components components={model.components} /></div>
      {model.repairNeeded
        ? <Notice tone="warning" icon="alert">The model files changed after verification. Delete the package and download it again from Models.</Notice>
        : !runtimeReady && <Notice tone="warning" icon="info">The image generation runtime is unavailable in this build.</Notice>}
    </Modal>;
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
  return <Modal title={repo} description="Choose a model and review its required files."
    headerDetails={<ModelCapabilityList capabilities={imageModelCapabilities(selected?.supportsEdit)} labels />}
    onClose={() => { if (!busy) onClose(); }}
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
              titleDetails={<ModelCapabilityList capabilities={imageModelCapabilities(item.supportsEdit)} />}
              detail={<ModelSubtitle detail={[`On disk · ${imageModelDetails({...item, sizeBytes: pack?.sizeBytes ?? item.sizeBytes})}`,
                  count > 1 ? `${count} files` : null].filter(Boolean).join(" · ")} />}>
              {pack && present(pack.id) && <Badge tone="success">Downloaded</Badge>}
              {pack && damaged(pack.id) && <Badge tone="warning">Needs a new download</Badge>}
              {pack && queued(pack.id) && <Badge tone="neutral">In downloads</Badge>}
              {fit ? <DownloadFitBadge {...fit} /> : <DownloadFitBadge tone="warning"
                label={item.reason ? "Unavailable" : "Choose required files"} reason={item.reason || "Select a verified component combination."} />}
            </ModelDownloadFile>;
          })}
        </div>
        {selected && (requiresChoice || showComponents) && <section className="surface-inset model-download-auxiliaries" aria-label="Required files">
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
