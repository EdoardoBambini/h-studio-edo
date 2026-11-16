import { describe, expect, it } from "vitest";
import {
  imageGenerationLocalChoices, imageGenerationSkillDraft, imageGenerationSkillDirty, imageGenerationSkillInput,
  type ImageGenerationSkillConfig,
} from "./imageGenerationSkill";
import type { ImageCatalogEntry } from "./types";

const saved: ImageGenerationSkillConfig = {source: "local", localProfileId: "private-profile", remoteUrl: "https://example.com/v1/images/generations", remoteModel: "image-model", hasApiKey: true};
const profiles = [
  {id: "private-profile", apiAlias: "private-image", name: "Private image", imageModelId: "installed", enabled: false},
  {id: "missing-profile", apiAlias: "missing", name: "Missing model", imageModelId: "missing", enabled: true},
  {id: "repair-profile", apiAlias: "repair", name: "Repair model", imageModelId: "damaged", enabled: true},
];
const models = [{id: "installed", name: "Installed image model"}, {id: "damaged", name: "Damaged image model", repairNeeded: true}] as ImageCatalogEntry[];

describe("image generation skill configuration", () => {
  it("allows private installed configurations and retains exact stable profile IDs", () => {
    const choices = imageGenerationLocalChoices(profiles, models);
    expect(choices[0]).toMatchObject({id: "private-profile", name: "Private image", unavailable: undefined});
    expect(imageGenerationSkillInput(imageGenerationSkillDraft(saved), choices).localProfileId).toBe("private-profile");
    expect(choices[1].unavailable).toContain("Install it in Models");
    expect(choices[2].unavailable).toContain("Download it again in Models");
  });

  it("requires a usable installed configuration for local generation", () => {
    const choices = imageGenerationLocalChoices(profiles, models);
    for (const localProfileId of ["", "deleted", "missing-profile", "repair-profile"])
      expect(() => imageGenerationSkillInput({...imageGenerationSkillDraft(saved), localProfileId}, choices)).toThrow();
  });

  it("checks remote endpoint URLs independently of local model availability", () => {
    const draft = {...imageGenerationSkillDraft(saved), source: "remote" as const, localProfileId: "deleted"};
    expect(imageGenerationSkillInput({...draft, remoteUrl: " http://localhost:8080/v1/images/generations "}, [])).toMatchObject({source: "remote", remoteUrl: "http://localhost:8080/v1/images/generations"});
    for (const remoteUrl of ["", "example.com", "file:///private/image", "https://secret@example.com/images", "https://example.com/images#fragment"])
      expect(() => imageGenerationSkillInput({...draft, remoteUrl}, [])).toThrow();
  });

  it("does not expose a saved key and distinguishes preserving, replacing and clearing it", () => {
    const draft = imageGenerationSkillDraft({...saved, apiKey: "never-read-back"} as ImageGenerationSkillConfig);
    expect(JSON.stringify(draft)).not.toContain("never-read-back");
    const choices = imageGenerationLocalChoices(profiles, models);
    expect(imageGenerationSkillInput(draft, choices)).not.toHaveProperty("apiKey");
    expect(imageGenerationSkillInput({...draft, apiKey: "replacement"}, choices)).toHaveProperty("apiKey", "replacement");
    expect(imageGenerationSkillInput({...draft, removeApiKey: true}, choices)).toHaveProperty("removeApiKey", true);
    expect(imageGenerationSkillInput({...draft, removeApiKey: true, apiKey: "replacement"}, choices)).not.toHaveProperty("removeApiKey");
  });

  it("preserves both sources' settings and recognizes unsaved key edits", () => {
    const draft = imageGenerationSkillDraft(saved);
    expect(imageGenerationSkillDirty(draft, saved)).toBe(false);
    for (const change of [{source: "remote" as const}, {remoteModel: "new-model"}, {localProfileId: "new-profile"}, {apiKey: "key"}, {removeApiKey: true}])
      expect(imageGenerationSkillDirty({...draft, ...change}, saved)).toBe(true);
    const input = imageGenerationSkillInput(draft, imageGenerationLocalChoices(profiles, models));
    expect(input).toMatchObject({remoteUrl: saved.remoteUrl, remoteModel: saved.remoteModel});
  });
});

it("saves a local choice without persisting unfinished remote edits or a hidden replacement key", () => {
  const saved = {source: "remote" as const, localProfileId: "local", remoteUrl: "https://example.com/images/generations", remoteModel: "saved-model", hasApiKey: true};
  const draft = {...imageGenerationSkillDraft(saved), source: "local" as const, remoteUrl: "unfinished", remoteModel: "unfinished", apiKey: "not-saved"};
  const config = imageGenerationSkillInput(draft, [{id:"local",name:"Image",description:""}], saved);
  expect(config).toEqual({source:"local",localProfileId:"local",remoteUrl:saved.remoteUrl,remoteModel:saved.remoteModel});
});
