import { describe, expect, it } from "vitest";
import {
  newProfile,
  usesModelSamplingDefaults,
  initialCustomSampling,
  samplingProfileForSave,
} from "./ProfileEditor";
import type { ScannedModel } from "./lib/types";
function model(contextLength: number | null): ScannedModel {
  return {
    id: "example",
    name: "Example",
    path: "/models/example.gguf",
    sizeBytes: 1,
    quantization: "Q4_K_M",
    architecture: "example",
    contextLength,
    isAuxiliary: false,
    exposed: false,
    modifiedAt: null,
  };
}
describe("new API profile allocation", () => {
  it("starts below the app allocation when a model declares a smaller training limit", () => {
    expect(newProfile(model(4096), 32768).contextSize).toBe(4096);
  });
  it("does not allocate a model’s full training limit when the app default is smaller", () => {
    expect(newProfile(model(131072), 32768).contextSize).toBe(32768);
  });
  it("uses the current app allocation when no valid model limit is available", () => {
    expect(newProfile(model(null), 16384).contextSize).toBe(16384);
    expect(newProfile(model(256), 16384).contextSize).toBe(16384);
  });
  it("leaves sampling and effort unset so GGUF and request defaults remain effective", () => {
    const source = model(32768);
    source.modelDefaults = {
      temperature: 0.65,
      topP: 0.9,
      topK: 20,
      minP: null,
      repeatPenalty: 1.1,
      source: "gguf",
    };
    const profile = newProfile(source, 16384);
    expect([
      profile.temperature,
      profile.topP,
      profile.topK,
      profile.minP,
      profile.repeatPenalty,
      profile.reasoningEffort,
    ]).toEqual([null, null, null, null, null, null]);
  });
});

describe("sampling model-default mode", () => {
  it("starts inherited unless an existing profile has a custom sampling field", () => {
    const profile = newProfile(model(32768));
    expect(usesModelSamplingDefaults(profile)).toBe(true);
    expect(usesModelSamplingDefaults({ ...profile, temperature: 0 })).toBe(
      false,
    );
  });
  it("initializes custom fields from known GGUF values without inventing missing defaults", () => {
    const profile = newProfile(model(32768));
    const defaults = {
      temperature: 0.65,
      topP: 0.9,
      topK: null,
      minP: null,
      repeatPenalty: null,
      source: "gguf" as const,
    };
    expect(initialCustomSampling(profile, defaults)).toEqual({
      temperature: 0.65,
      topP: 0.9,
      topK: null,
      minP: null,
      repeatPenalty: null,
    });
    expect(initialCustomSampling(profile)).toEqual({
      temperature: null,
      topP: null,
      topK: null,
      minP: null,
      repeatPenalty: null,
    });
  });
  it("saves model-default mode as null fields while retaining the temporary custom draft", () => {
    const draft = {
      ...newProfile(model(32768)),
      temperature: 0.25,
      topP: 0.8,
      topK: 10,
      minP: 0.1,
      repeatPenalty: 1.2,
    };
    const saved = samplingProfileForSave(draft, true);
    expect(usesModelSamplingDefaults(saved)).toBe(true);
    expect(draft.temperature).toBe(0.25);
    expect(saved.contextSize).toBe(draft.contextSize);
    expect(samplingProfileForSave(draft, false)).toEqual(draft);
  });
});
