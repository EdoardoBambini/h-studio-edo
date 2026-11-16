import { describe, expect, it } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import {
  ProfileEditor,
  usesModelSamplingDefaults,
  initialCustomSampling,
  samplingProfileForSave,
  profileAuxiliaryModes,
  recommendedDraft,
} from "./ProfileEditor";
import { AUTO_CONTEXT } from "./lib/modelContext";
import { DEFAULT_SETTINGS } from "./lib/bridge";
import type { ModelProfile, ScannedModel } from "./lib/types";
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
function configuration(model: ScannedModel): ModelProfile {
  return {
    id: "fixture-configuration",
    isDefault: false,
    apiAlias: model.id,
    name: model.name,
    modelPath: model.path,
    enabled: true,
    contextSize: null,
    reasoning: "auto",
    reasoningBudget: null,
    reasoningEffort: null,
    temperature: null,
    topP: null,
    topK: null,
    minP: null,
    repeatPenalty: null,
    gpuLayers: null,
    device: null,
    projectorPath: null,
    visionMode: "off",
    accelerationMode: "off",
    draft: null,
    lora: null,
    flashAttention: null,
    fit: null,
  };
}

describe("new model configuration allocation", () => {
  it.each([0, null])(
    "shows explicit and inherited model limit when app default uses the model limit (profile %s)",
    (contextSize) => {
      const source = model(131072);
      const html = renderToStaticMarkup(
        createElement(ProfileEditor, {
          profile: { ...configuration(source), contextSize },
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
        profile: configuration(source),
        settings: DEFAULT_SETTINGS,
        library: [source],
        busy: false,
        onSave: () => {},
        onClose: () => {},
      })
    );
    expect(html).toContain(
      `<span>Provider default · Auto (determined when loaded)</span>`
    );
    expect(html).not.toContain("Model maximum");
  });

});

describe("model and variant settings", () => {
  function render(isDefault: boolean, saved: boolean) {
    const source = model(32768);
    const profile = {...configuration(source), isDefault};
    return renderToStaticMarkup(createElement(ProfileEditor, {
      profile,
      settings: {...DEFAULT_SETTINGS, modelProfiles: saved ? [profile] : []},
      library: [source],
      busy: false,
      onSave: () => {},
      onDelete: () => {},
      onDeleteModel: () => {},
      onClose: () => {},
    }));
  }

  it("keeps the automatic model configuration editable without offering to delete it", () => {
    const html = render(true, true);
    expect(html).toContain('aria-label="Example&#x27;s settings"');
    expect(html).toContain("Save changes");
    expect(html).not.toContain("Delete variant");
    expect(html).toContain("Delete model");
    expect(html).not.toContain("Delete profile");
    expect(html).toContain("General");
    expect(html).toContain("Text generation");
    expect(html).toContain(">Info</button>");
    expect(html.indexOf(">Info</button>")).toBeGreaterThan(html.indexOf(">Auxiliaries</button>"));
    expect(html).not.toContain('/models/example.gguf');
    expect(html).toContain("Available to harnesses");
    expect(html).not.toContain('>Advanced<');
    expect(html.indexOf('Available to harnesses')).toBeLessThan(html.indexOf('Model ID'));
    expect(html.indexOf('Model ID')).toBeLessThan(html.indexOf('Display name'));
    expect(html.indexOf('Memory estimate')).toBeGreaterThan(html.indexOf('Context window'));
  });

  it("distinguishes creating an independent variant from editing a saved one", () => {
    expect(render(false, false)).toContain('aria-label="Example&#x27;s settings"');
    const html = render(false, true);
    expect(html).toContain('aria-label="Example&#x27;s settings"');
    expect(html).toContain("Delete variant");
    expect(html).not.toContain("Delete model");
    expect(html).toContain("Save changes");
  });
});

describe("auxiliary profile choices", () => {
  it("keeps existing explicit files manual and keeps new acceleration off", () => {
    const profile = configuration(model(32768));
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
    const profile = configuration(model(32768));
    expect(usesModelSamplingDefaults(profile)).toBe(true);
    expect(usesModelSamplingDefaults({ ...profile, temperature: 0 })).toBe(
      false
    );
  });
  it("initializes custom fields from known GGUF values without inventing missing defaults", () => {
    const profile = configuration(model(32768));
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
      ...configuration(model(32768)),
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
