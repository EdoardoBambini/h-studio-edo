import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ImageGenerationSkillFields } from "./ImageGenerationSkillSettings";
import { imageGenerationSkillDraft, type ImageGenerationSkillConfig } from "./lib/imageGenerationSkill";

const saved: ImageGenerationSkillConfig = {source: "local", localProfileId: "private-profile", remoteUrl: "https://images.example/v1/images/generations", remoteModel: "image-v1", hasApiKey: true};
const choices = [{id: "private-profile", name: "Private image model", description: "Saved model configuration"}];

describe("image generation skill settings", () => {
  it("shows the selected local configuration without API, loading or inference controls", () => {
    const html = renderToStaticMarkup(createElement(ImageGenerationSkillFields, {draft: imageGenerationSkillDraft(saved), saved, choices, onChange: () => {}}));
    expect(html).toContain("Generation source");
    expect(html).toContain("Private image model");
    expect(html).toContain("Image model configuration");
    expect(html).not.toContain("Image endpoint URL");
    expect(html).not.toContain("Load model");
    expect(html).not.toContain("Available to harnesses");
  });

  it("shows remote endpoint credentials without revealing a saved API key", () => {
    const html = renderToStaticMarkup(createElement(ImageGenerationSkillFields, {draft: {...imageGenerationSkillDraft(saved), source: "remote"}, saved, choices: [], onChange: () => {}}));
    expect(html).toContain("Image endpoint URL");
    expect(html).toContain('value="https://images.example/v1/images/generations"');
    expect(html).toContain('value="image-v1"');
    expect(html).toContain('type="password"');
    expect(html).toContain('placeholder="Saved key"');
    expect(html).toContain("Remove saved API key");
    expect(html).not.toContain("Image model configuration");
  });

  it("explains how to recover a missing saved local configuration", () => {
    const html = renderToStaticMarkup(createElement(ImageGenerationSkillFields, {draft: imageGenerationSkillDraft(saved), saved, choices: [], onChange: () => {}}));
    expect(html).toContain("Unavailable configuration");
    expect(html).toContain("Choose another configuration or add one in Models");
    expect(html).toContain('id="image-skill-profile"');
  });
});
