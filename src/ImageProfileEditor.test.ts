import {describe, expect, it} from "vitest";
import {createElement} from "react";
import {renderToStaticMarkup} from "react-dom/server";
import {ImageProfileEditor} from "./ImageProfileEditor";
import type {ImageProfile} from "./lib/imageProfiles";

const profile: ImageProfile = {id: "image-settings", apiAlias: "image-model", name: "Image model", imageModelId: "image-bundle", enabled: false};
const render = (isDefault: boolean, creating = false) => renderToStaticMarkup(createElement(ImageProfileEditor, {
  profile: {...profile, isDefault}, creating, busy: false, aliasTaken: () => false,
  onSave: () => {}, onDelete: () => {}, onDeleteModel: () => {}, onClose: () => {},
}));

describe("image model and variant settings", () => {
  it("protects the automatic configuration while retaining editable model settings", () => {
    const html = render(true);
    expect(html).toContain('aria-label="Image model&#x27;s settings"');
    expect(html).not.toContain("Delete variant");
    expect(html).toContain("Delete model");
    expect(html).toContain("Save changes");
    expect(html).toContain("Display name");
    expect(html).toContain("Image generation");
    expect(html).toContain(">General</button>");
    expect(html).toContain(">Info</button>");
    expect(html).toContain("Available to harnesses");
    expect(html).not.toContain('>Advanced<');
    expect(html.indexOf('Available to harnesses')).toBeLessThan(html.indexOf('Model ID'));
    expect(html.indexOf('Model ID')).toBeLessThan(html.indexOf('Display name'));
  });

  it("uses an explicit creation flag without treating a missing delete callback as a new variant", () => {
    expect(render(false, true)).toContain('aria-label="Image model&#x27;s settings"');
    const html = render(false);
    expect(html).toContain('aria-label="Image model&#x27;s settings"');
    expect(html).toContain("Delete variant");
    expect(html).not.toContain("Delete model");
    expect(html).toContain("Save changes");
  });
});
