import {createElement} from "react";
import {renderToStaticMarkup} from "react-dom/server";
import {describe, expect, it} from "vitest";
import {ImageModelInfo, TextModelInfo} from "./ModelInfo";
import type {ImageCatalogEntry, ModelProfile, ScannedModel} from "./lib/types";

const text: ScannedModel = {
  id: "text", name: "Text model", path: "/real/model.gguf", sizeBytes: 1024,
  architecture: "llama", quantization: "Q4_K_M", contextLength: 32768,
  isAuxiliary: false, exposed: false, modifiedAt: null, configurationIds: ["settings"],
};
const configuration: ModelProfile = {
  id: "settings", name: "Display name", apiAlias: "public-name", modelPath: "/linked/model.gguf",
  enabled: false, contextSize: null, reasoning: "auto", reasoningBudget: null, reasoningEffort: null,
  temperature: null, topP: null, topK: null, minP: null, repeatPenalty: null,
  gpuLayers: null, device: null, projectorPath: null, draft: null, lora: null, flashAttention: null, fit: null,
};
const image: ImageCatalogEntry = {
  id: "image", name: "Image model", family: "flux", description: "", repo: "author/model",
  file: "model-Q4_0.gguf", license: "Apache-2.0", sizeBytes: 2048, supportsEdit: true,
  width: 1024, height: 768,
  components: [{kind: "vae", name: "ae.safetensors", file: "/models/ae.safetensors", sizeBytes: 512}],
};

describe("model settings Info", () => {
  it("preserves GGUF metadata and resolves configuration names through owner file identity", () => {
    const html = renderToStaticMarkup(createElement(TextModelInfo, {model: text, profiles: [configuration], library: [text]}));
    for (const value of ["Q4_K_M", "llama", "32,768", "/real/model.gguf", "public-name"])
      expect(html).toContain(value);
    expect(html).not.toContain("/linked/model.gguf");
  });

  it("retains missing metadata and file error messages", () => {
    const html = renderToStaticMarkup(createElement(TextModelInfo, {
      model: {...text, quantization: null, architecture: null, contextLength: null, error: "File is not readable"}, profiles: [],
    }));
    expect(html).toContain("Not available");
    expect(html).toContain("File is not readable");
    expect(html).toContain("None");
  });

  it("preserves image metadata, components and only this model's configuration IDs", () => {
    const html = renderToStaticMarkup(createElement(ImageModelInfo, {model: image, profiles: [
      {id: "one", imageModelId: "image", name: "Image", apiAlias: "image-alias", enabled: false},
      {id: "two", imageModelId: "other", name: "Other", apiAlias: "other-alias", enabled: true},
    ]}));
    for (const value of ["flux", "GGUF", "Q4_0", "1024 × 768", "author/model", "Apache-2.0", "VAE", "ae.safetensors", "image-alias"])
      expect(html).toContain(value);
    expect(html).not.toContain("other-alias");
  });

  it("shows known image runtime failures and prioritizes package repair", () => {
    const render = (repairNeeded?: boolean) => renderToStaticMarkup(createElement(ImageModelInfo, {
      model: {...image, repairNeeded}, runtimeReady: false,
    }));
    expect(render()).toContain("runtime is unavailable");
    expect(render(true)).toContain("files changed after verification");
    expect(render(true)).not.toContain("runtime is unavailable");
  });
});
