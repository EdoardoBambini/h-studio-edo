import type { DraftProfile, ScannedModel } from "./types";

export const draftMethodLabel = (method: DraftProfile["specType"]) => ({
  "draft-simple": "Draft", "draft-dflash": "DFlash", "draft-mtp": "MTP", "draft-eagle3": "EAGLE3", "draft-dspark": "DSpark",
})[method];

export function chatProfileModelReason(model: ScannedModel): string | undefined {
  if (model.error || model.compatibilityError) return model.error || model.compatibilityError || undefined;
  if (model.role === "embedding") return "Embedding and encoder models cannot be used for generative chat profiles.";
  if (model.isAuxiliary) return "Auxiliary weights require a compatible primary model.";
  return undefined;
}

/** This is a role filter, not a claim of target compatibility. The provider
 * validates the selected pair's architecture, layout and vocabulary on save. */
export function draftCandidates(models: ScannedModel[], method: DraftProfile["specType"], targetPath: string): ScannedModel[] {
  return models.filter(model => {
    if (model.path === targetPath || model.error || model.compatibilityError || model.role === "projector" || model.role === "adapter" || model.role === "embedding") return false;
    const arch = model.architecture?.toLowerCase();
    const name = model.path.replaceAll("\\", "/").split("/").pop()?.toLowerCase() || "";
    if (method === "draft-simple") return !model.isAuxiliary && model.role !== "draft";
    if (model.capabilities?.draftMethod) return model.capabilities.draftMethod === method;
    if (method === "draft-dflash") return arch === "dflash" || model.isAuxiliary && /(?:^|[-_])dflash(?:[-_.]|$)/.test(name);
    if (method === "draft-eagle3") return arch === "eagle3";
    if (method === "draft-dspark") return arch === "dspark" || model.isAuxiliary && /^dspark[-_]/.test(name);
    return model.role === "draft" && (["qwen35", "qwen35moe", "qwen3next", "deepseek2", "deepseek3"].includes(arch || "") || arch?.endsWith("-assistant") === true)
      || model.isAuxiliary && /^mtp[-_]/.test(name);
  });
}
