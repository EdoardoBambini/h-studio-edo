import type { ImageJob } from "./types";
import { modelLoadSuffix, type ModelLoadStage } from "./modelLoadProgress";
export interface ProviderModelControl {
  id: string;
  name: string;
  enabled: boolean;
  available?: boolean;
  state: string;
  activeRequests: number;
  contextSize: number | null;
  idleRemainingSeconds: number | null;
  idleCountdownEstimated: boolean;
  error: string | null;
  loadProgress?: number;
  loadStage?: ModelLoadStage;
}
export interface ProviderModels {
  providerRunning: boolean;
  maxLoadedModels: number;
  idleTimeoutSeconds: number;
  sharedMemoryScheduling?: boolean;
  models: ProviderModelControl[];
  imageJob?: ImageJob | null;
  imageProfiles?: {id: string; apiAlias: string; name: string; enabled: boolean}[];
}
export function modelControlState(model:ProviderModelControl):string {
  if (model.state === "queued") return "Waiting to load";
  if (model.state === "loading") return `Loading${modelLoadSuffix(model.loadProgress, model.loadStage)}`;
  if (model.activeRequests > 0) return model.activeRequests === 1 ? "Working" : `${model.activeRequests} active requests`;
  switch(model.state) {
    case "loaded": return "Ready";
    case "sleeping": return "Released";
    case "unloading": return "Unloading";
    case "transitioning": return "Updating";
    case "failed": return "Failed to load";
    default:return "Not loaded";
  }
}
export function modelAction(model:ProviderModelControl):"load"|"unload" {
  return model.state === "loaded" ? "unload" : "load";
}
export function modelActionBlocked(model:ProviderModelControl,running:boolean):string|null {
  if (!running) return "Start the provider before loading a model.";
  if (model.available === false) return model.error || "The model files or settings are unavailable. Check Models.";
  if (model.state === "queued") return "Waiting to load";
  if (model.activeRequests > 0) return "Wait for this model's current requests to finish.";
  if (["loading","unloading","transitioning"].includes(model.state)) return "Wait for this model's current operation to finish.";
  return null;
}
export function idleLabel(seconds:number):string {
  const remaining=Math.max(0,Math.ceil(seconds));
  return remaining < 60 ? `≈${remaining}s until release` : `≈${Math.floor(remaining/60)}m ${remaining%60}s until release`;
}
