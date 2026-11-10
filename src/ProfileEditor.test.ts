import { describe, expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import {
  ProfileEditor,
  newProfile,
  usesModelSamplingDefaults,
  initialCustomSampling,
  samplingProfileForSave,
  profileAuxiliaryModes,
  recommendedDraft,
} from "./ProfileEditor";
import { AUTO_CONTEXT } from "./lib/modelContext";
import { DEFAULT_SETTINGS } from "./lib/bridge";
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
  it.each([0, null])(
    "shows explicit and inherited model limit when app default uses the model limit (profile %s)",
    (contextSize) => {
      const source = model(131072);
      const html = renderToStaticMarkup(
        createElement(ProfileEditor, {
          profile: { ...newProfile(source), contextSize },
          settings: { ...DEFAULT_SETTINGS, contextSize: 0 },
          library: [source],
          busy: false,
          onSave: () => {},
          onClose: () => {},
        })
      );
      const control = html.match(
        /<button[^>]*id="context-window"[^>]*>(.*?)<\/button>/s
      )?.[1];
      expect(control).toContain(
        `<span>${
          contextSize === null ? "Provider default · " : ""
        }Model limit · ${(131072).toLocaleString()} tokens</span>`
      );
      expect(control).not.toContain("Choose an option");
    }
  );
  it("defaults to Auto in the provider while new model profiles inherit that setting", () => {
    const source = model(131072);
    expect(DEFAULT_SETTINGS.contextSize).toBe(AUTO_CONTEXT);
    const html = renderToStaticMarkup(
      createElement(ProfileEditor, {
        profile: newProfile(source),
        settings: DEFAULT_SETTINGS,
        library: [source],
        busy: false,
        onSave: () => {},
        onClose: () => {},
      })
    );
    expect(html).toContain(
      `<span>Provider default · Auto · determined when loaded</span>`
    );
    expect(html).not.toContain("Model maximum");
  });
  it("inherits the model-derived policy rather than baking a global token cap", () => {
    expect(newProfile(model(4096)).contextSize).toBeNull();
    expect(newProfile(model(131072)).contextSize).toBeNull();
  });
  it("keeps inheritance when the declared model context is unknown or app default is custom", () => {
    expect(newProfile(model(null), 16384).contextSize).toBeNull();
    expect(newProfile(model(131072), 32768).contextSize).toBeNull();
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

describe("auxiliary profile choices", () => {
  it("keeps existing explicit files manual and keeps new acceleration off", () => {
    const profile = newProfile(model(32768));
    expect(profileAuxiliaryModes(profile)).toEqual({ vision: "off", acceleration: "off" });
    const legacy = { ...profile, visionMode: undefined, accelerationMode: undefined, projectorPath: "/models/projector.gguf",
      draft: recommendedDraft({ id: "mtp", name: "MTP", kind: "draft-mtp", sizeBytes: 1, localPath: "/models/mtp.gguf" }) };
    expect(profileAuxiliaryModes(legacy)).toEqual({ vision: "manual", acceleration: "manual" });
    expect(profileAuxiliaryModes({ ...legacy, visionMode: "auto", accelerationMode: "off" })).toEqual({ vision: "auto", acceleration: "off" });
  });

  it("uses built-in MTP without an external path and keeps prior Auto when the recommendation is unavailable", () => {
    const embedded = recommendedDraft({ id: "embedded", name: "Built-in MTP", kind: "draft-mtp", sizeBytes: 0, embedded: true });
    expect(embedded).toMatchObject({ specType: "draft-mtp", embedded: true, modelPath: "" });
    expect(recommendedDraft({ id: "draft", name: "DSpark", kind: "draft-dspark", sizeBytes: 1 }, embedded)).toBe(embedded);
    expect(recommendedDraft({ id: "draft", name: "DSpark", kind: "draft-dspark", sizeBytes: 1, localPath: "/models/dspark.gguf" }, embedded))
      .toMatchObject({ specType: "draft-dspark", embedded: false, modelPath: "/models/dspark.gguf" });
  });
});

describe("sampling model-default mode", () => {
  it("starts inherited unless an existing profile has a custom sampling field", () => {
    const profile = newProfile(model(32768));
    expect(usesModelSamplingDefaults(profile)).toBe(true);
    expect(usesModelSamplingDefaults({ ...profile, temperature: 0 })).toBe(
      false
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
