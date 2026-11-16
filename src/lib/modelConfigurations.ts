import type { ModelProfile, ScannedModel } from "./types";
import type { ImageProfile } from "./imageProfiles";

type Configuration = ModelProfile | ImageProfile;
const libraryIndices = new WeakMap<readonly ScannedModel[], {ids: Map<string, ScannedModel>; paths: Map<string, ScannedModel>}>();
const defaultIndices = new WeakMap<readonly ModelProfile[], {ids: Map<string, ModelProfile>; paths: Map<string, ModelProfile>}>();

/** Configuration identity is independent of its editable name and public alias. */
export function modelDefault(profiles: readonly ModelProfile[], path: string, configurationId?: string | null) {
  let index = defaultIndices.get(profiles);
  if (!index) {
    index = {ids:new Map(),paths:new Map()};
    for (const profile of profiles) if (profile.isDefault) {
      index.ids.set(profile.id,profile);
      if (!index.paths.has(profile.modelPath)) index.paths.set(profile.modelPath,profile);
    }
    defaultIndices.set(profiles,index);
  }
  return configurationId ? index.ids.get(configurationId) : index.paths.get(path);
}
export function imageDefault(profiles: ImageProfile[], id: string) {
  return profiles.find(profile => profile.isDefault && profile.imageModelId === id);
}
/** The owner resolves real file identity; browser paths cannot resolve symlinks. */
export function configurationModel(profile: ModelProfile, models: readonly ScannedModel[]) {
  // React and IPC replace these arrays. Index once per snapshot rather than
  // scanning the entire library for every model in every selector render.
  let index = libraryIndices.get(models);
  if (!index) {
    index = {ids:new Map(),paths:new Map()};
    for (const model of models) {
      for (const id of model.configurationIds ?? []) index.ids.set(id,model);
      if (model.defaultConfigurationId) index.ids.set(model.defaultConfigurationId,model);
      if (!index.paths.has(model.path)) index.paths.set(model.path,model);
    }
    libraryIndices.set(models,index);
  }
  return index.ids.get(profile.id) ?? index.paths.get(profile.modelPath);
}

/** A variant is a snapshot of the current settings, including deliberate Off overrides. */
export function createModelVariant<T extends Configuration>(base: T, profiles: Configuration[], id: string): T {
  const stem = `${base.apiAlias.slice(0, 140)}-variant`;
  let alias = stem;
  for (let suffix = 2; profiles.some(profile => profile.apiAlias === alias); suffix++) alias = `${stem}-${suffix}`;
  const name = `${base.name.slice(0, 180)} variant`;
  return {...structuredClone(base), id, name, apiAlias: alias, isDefault: false};
}
