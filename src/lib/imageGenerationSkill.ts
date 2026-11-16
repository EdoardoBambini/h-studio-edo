import type { ImageProfile } from "./imageProfiles";
import type { ImageCatalogEntry } from "./types";

export interface ImageGenerationSkillConfig {
  source: "local" | "remote";
  localProfileId: string;
  remoteUrl: string;
  remoteModel: string;
  hasApiKey: boolean;
}

export interface ImageGenerationSkillInput {
  source: ImageGenerationSkillConfig["source"];
  localProfileId: string;
  remoteUrl: string;
  remoteModel: string;
  apiKey?: string;
  removeApiKey?: boolean;
}

export interface ImageGenerationSkillDraft extends ImageGenerationSkillConfig {
  apiKey: string;
  removeApiKey: boolean;
}

export interface ImageGenerationLocalChoice {
  id: string;
  name: string;
  description: string;
  unavailable?: string;
}

export function imageGenerationLocalChoices(profiles: readonly ImageProfile[], models: readonly ImageCatalogEntry[]): ImageGenerationLocalChoice[] {
  return profiles.map(profile => {
    const model = models.find(item => item.id === profile.imageModelId);
    return {
      id: profile.id,
      name: profile.name.trim() || profile.apiAlias,
      description: [model?.name, profile.apiAlias].filter(Boolean).join(" · "),
      unavailable: !model ? "Model is missing. Install it in Models." : model.repairNeeded ? "Model needs repair. Download it again in Models." : undefined,
    };
  });
}

export function imageGenerationSkillDraft(config: ImageGenerationSkillConfig): ImageGenerationSkillDraft {
  return {source: config.source, localProfileId: config.localProfileId, remoteUrl: config.remoteUrl, remoteModel: config.remoteModel, hasApiKey: config.hasApiKey, apiKey: "", removeApiKey: false};
}

export function imageGenerationSkillDirty(draft: ImageGenerationSkillDraft, saved: ImageGenerationSkillConfig): boolean {
  return draft.source !== saved.source || draft.localProfileId !== saved.localProfileId || draft.remoteUrl !== saved.remoteUrl || draft.remoteModel !== saved.remoteModel || !!draft.apiKey || draft.removeApiKey;
}

export class ImageGenerationSkillFieldError extends Error {
  constructor(readonly field: string, message: string) { super(message); }
}

export function imageGenerationSkillInput(draft: ImageGenerationSkillDraft, choices: readonly ImageGenerationLocalChoice[], saved?: ImageGenerationSkillConfig): ImageGenerationSkillInput {
  const localProfileId = draft.localProfileId.trim(), remoteUrl = draft.remoteUrl.trim(), remoteModel = draft.remoteModel.trim();
  if (draft.source === "local") {
    const selected = choices.find(choice => choice.id === localProfileId);
    if (!selected) throw new ImageGenerationSkillFieldError("image-skill-profile", "Choose an installed image model configuration. Add one in Models if the list is empty.");
    if (selected.unavailable) throw new ImageGenerationSkillFieldError("image-skill-profile", selected.unavailable);
  } else {
    let url: URL;
    try { url = new URL(remoteUrl); }
    catch { throw new ImageGenerationSkillFieldError("image-skill-url", "Enter the full image generation endpoint URL."); }
    if (!["http:", "https:"].includes(url.protocol) || !url.hostname || url.username || url.password || url.hash)
      throw new ImageGenerationSkillFieldError("image-skill-url", "Use an HTTP or HTTPS endpoint without embedded credentials or a fragment.");
  }
  if (draft.source === "local" && saved) {
    // Saving a local choice must not validate or persist unfinished, hidden
    // remote fields. Retain the last saved connection and its private key.
    return {source: "local", localProfileId, remoteUrl: saved.remoteUrl, remoteModel: saved.remoteModel};
  }
  return {
    source: draft.source, localProfileId, remoteUrl, remoteModel,
    ...(draft.apiKey ? {apiKey: draft.apiKey} : {}),
    ...(draft.removeApiKey && !draft.apiKey ? {removeApiKey: true} : {}),
  };
}
