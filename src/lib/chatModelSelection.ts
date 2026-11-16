import type {AgentSession} from "./agent";
import {IMAGE_PROFILE_PREFIX, resolveImageProfile, type ImageProfile} from "./imageProfiles";
import type {ModelProfile, ScannedModel} from "./types";
import {configurationModel} from "./modelConfigurations";
import {chatProfileModelReason} from "./draftModels";

export const configurationSelection = (id: string) => `configuration:${id}`;

/** Keep each model followed by its variants, with the model's own settings first. */
export function availableChatConfigurations(profiles: readonly ModelProfile[], library: ScannedModel[]) {
  const groups = new Map<string, ModelProfile[]>();
  for (const profile of profiles) {
    const model = configurationModel(profile, library);
    if (!model || chatProfileModelReason(model)) continue;
    const key = model.id || model.path;
    const group = groups.get(key) || [];
    group.push(profile);
    groups.set(key, group);
  }
  return [...groups.values()].flatMap(group => group.sort((a, b) => Number(!!b.isDefault) - Number(!!a.isDefault)));
}

/** A saved identity must never fall back to another configuration reusing its alias. */
export function resolveChatConfiguration(selection: Pick<AgentSession, "profileAlias" | "profileId" | "externalModelId">,
  profiles: readonly ModelProfile[], imageProfiles: readonly ImageProfile[]) {
  if (selection.externalModelId) return {};
  if (selection.profileId) return {
    profile: profiles.find(profile => profile.id === selection.profileId),
    imageProfile: imageProfiles.find(profile => profile.id === selection.profileId),
  };
  const imageProfile = resolveImageProfile(selection.profileAlias, imageProfiles);
  return {profile: imageProfile ? undefined : profiles.find(profile => profile.apiAlias === selection.profileAlias), imageProfile};
}

/** Defaults fill only a genuinely new empty selection, never a removed one. */
export function initialChatSelection(draft: AgentSession, profiles: readonly ModelProfile[],
  imageProfiles: readonly ImageProfile[], externalId?: string | null): AgentSession {
  if (draft.profileId || draft.profileAlias || draft.externalModelId) return draft;
  const profile = profiles.find(profile => profile.isDefault) || profiles[0];
  const imageProfile = imageProfiles.find(profile => profile.isDefault) || imageProfiles[0];
  return {...draft,
    profileId: profile?.id || (!externalId ? imageProfile?.id : null) || null,
    profileAlias: profile?.apiAlias || (!externalId && imageProfile ? IMAGE_PROFILE_PREFIX + imageProfile.apiAlias : ""),
    externalModelId: !profile ? externalId || null : null,
  };
}
