import type { ImageProfile } from "./lib/imageProfiles";
import type { ImageCatalogEntry, ModelProfile, ScannedModel } from "./lib/types";
import { quantization } from "./lib/discovery";
import { configurationModel } from "./lib/modelConfigurations";
import { Notice, bytes, number } from "./ui";

/** Read-only model metadata, shared by model settings and file information. */
export function TextModelInfo({model, profiles, library}: {
  model: ScannedModel;
  profiles: readonly ModelProfile[];
  library?: readonly ScannedModel[];
}) {
  const configurations = profiles.filter(profile => configurationModel(profile, library || [model])?.id === model.id
    || profile.draft?.modelPath === model.path || profile.projectorPath === model.path
    || profile.lora?.modelPath === model.path).map(profile => profile.apiAlias
      + (profile.draft?.modelPath === model.path ? " (draft)" : "")
      + (profile.projectorPath === model.path ? " (vision projector)" : "")
      + (profile.lora?.modelPath === model.path ? " (LoRA adapter)" : ""));
  return <>
    <dl className="model-detail-grid">
      <div><dt>Quantization</dt><dd>{model.quantization || "Not available"}</dd></div>
      <div><dt>Size</dt><dd>{bytes(model.sizeBytes)}</dd></div>
      <div><dt>Architecture</dt><dd>{model.architecture || "Not available"}</dd></div>
      <div><dt>Model maximum context</dt><dd>{model.contextLength ? number(model.contextLength) : "Not available"}</dd></div>
      <div className="wide"><dt>Path</dt><dd>{model.path}</dd></div>
      <div className="wide"><dt>Model configurations</dt><dd>{configurations.join(", ") || "None"}</dd></div>
    </dl>
    {model.error && <Notice tone="warning">{model.error}</Notice>}
  </>;
}

const componentNames: Record<string, string> = {
  model: "Model", vae: "VAE", clipL: "CLIP-L", clipG: "CLIP-G", t5xxl: "T5-XXL", textEncoder: "Text encoder",
};

export function ImageModelInfo({model, profiles = [], runtimeReady}: {
  model: ImageCatalogEntry;
  profiles?: readonly ImageProfile[];
  runtimeReady?: boolean;
}) {
  return <>
    <dl className="model-detail-grid">
      <div><dt>Architecture</dt><dd>{model.family}</dd></div>
      <div><dt>Size</dt><dd>{bytes(model.sizeBytes)}</dd></div>
      <div><dt>Format</dt><dd>{model.file.toLowerCase().endsWith(".gguf") ? "GGUF" : "Safetensors"}</dd></div>
      <div><dt>Quantization</dt><dd>{quantization(model.file) || "Not available"}</dd></div>
      {!!model.width && !!model.height && <div><dt>Original resolution</dt><dd>{model.width} × {model.height}</dd></div>}
      <div><dt>Repository</dt><dd>{model.repo}</dd></div>
      <div><dt>License</dt><dd>{model.license || "Not available"}</dd></div>
      <div className="wide"><dt>Model IDs</dt><dd>{profiles.filter(profile => profile.imageModelId === model.id).map(profile => profile.apiAlias).join(", ") || "None"}</dd></div>
    </dl>
    <div className="surface-inset model-download-auxiliaries">
      {model.components.map(component => <div className="setting-row" key={component.kind}>
        <div><strong>{componentNames[component.kind] || component.kind}</strong><p className="form-help" title={component.file}>{component.name}</p></div>
        <span>{bytes(component.sizeBytes)}</span>
      </div>)}
    </div>
    {model.repairNeeded
      ? <Notice tone="warning" icon="alert">The model files changed after verification. Delete the package and download it again from Models.</Notice>
      : runtimeReady === false && <Notice tone="warning" icon="info">The image generation runtime is unavailable in this build.</Notice>}
  </>;
}
