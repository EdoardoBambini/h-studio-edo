import { Icon, type IconName } from "./icons";
import type { HubModel, ModelCapabilities, ModelProfile, ModelRole, ScannedModel } from "./lib/types";
import "./model-capabilities.css";

const definitions = {
  text: {icon: "text", label: "Text"},
  prompt: {icon: "text", label: "Text prompt"},
  tools: {icon: "tools", label: "Tools"},
  imageInput: {icon: "image", label: "Image input"},
  imageOutput: {icon: "image", label: "Image generation"},
  imageEdit: {icon: "edit", label: "Image editing"},
  embeddings: {icon: "layers", label: "Embeddings"},
} satisfies Record<string, {icon: IconName; label: string}>;

export type ModelCapability = keyof typeof definitions;

export function imageModelCapabilities(supportsEdit?: boolean): ModelCapability[] {
  return supportsEdit ? ["prompt", "imageOutput", "imageEdit"] : ["prompt", "imageOutput"];
}

export function localModelCapabilities(
  model: {role?: ModelRole; isAuxiliary: boolean; capabilities?: ModelCapabilities},
  hasProjector = false,
): ModelCapability[] {
  if (model.role === "embedding") return ["embeddings"];
  if (model.isAuxiliary) return [];
  const features: ModelCapability[] = ["text"];
  if (model.capabilities?.toolCalls === true) features.push("tools");
  if (model.capabilities?.imageInput === true || hasProjector) features.push("imageInput");
  if (model.capabilities?.imageOutput === true) features.push("imageOutput");
  return features;
}

export function hasConfiguredVision(modelPath: string, profiles: readonly ModelProfile[], library: readonly ScannedModel[]) {
  return profiles.some(profile => profile.modelPath === modelPath && profile.visionMode !== "off"
    && !!profile.projectorPath && library.some(file =>
      file.path === profile.projectorPath && file.capabilities?.imageInput === true && !file.error,
    ));
}

export function repositoryCapabilities(model: Pick<HubModel, "kind" | "tags" | "pipelineTag">): ModelCapability[] {
  const tags = new Set([model.pipelineTag, ...model.tags]);
  if (model.kind === "image") return imageModelCapabilities(tags.has("image-to-image"));
  if (tags.has("feature-extraction") || tags.has("sentence-similarity")) return ["embeddings"];
  const features: ModelCapability[] = ["text"];
  if (["tool-use", "tool-calling", "function-calling"].some(tag => tags.has(tag))) features.push("tools");
  if (tags.has("image-text-to-text") || tags.has("visual-question-answering")) features.push("imageInput");
  return features;
}

export function ModelCapabilityList({capabilities, labels = false}: {
  capabilities: readonly ModelCapability[];
  labels?: boolean;
}) {
  if (!capabilities.length) return null;
  return <span className={`model-capabilities${labels ? " with-labels" : ""}`} role="list" aria-label="Model capabilities">
    {capabilities.map(capability => {
      const {icon, label} = definitions[capability];
      return <span key={capability} role="listitem" title={label} aria-label={labels ? undefined : label}>
        <Icon name={icon} />{labels && <span>{label}</span>}
      </span>;
    })}
  </span>;
}

export function ModelSubtitle({detail, capabilities}: {
  detail: string;
  capabilities: readonly ModelCapability[];
}) {
  return <span className="model-subtitle">
    <ModelCapabilityList capabilities={capabilities} />
    <span className="model-subtitle-detail" title={detail}>{detail}</span>
  </span>;
}
