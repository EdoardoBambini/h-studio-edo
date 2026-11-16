import {describe, expect, it} from "vitest";
import {createElement} from "react";
import {renderToStaticMarkup} from "react-dom/server";
import {ImageProfileEditor} from "./ImageProfileEditor";
import type {ImageProfile} from "./lib/imageProfiles";

const profile: ImageProfile = {id: "image-settings", apiAlias: "image-model", name: "Image model", imageModelId: "image-bundle", enabled: false};
const render = (isDefault: boolean, creating = false) => renderToStaticMarkup(createElement(ImageProfileEditor, {
  profile: {...profile, isDefault}, creating, busy: false, aliasTaken: () => false,
  onSave: () => {}, onDelete: () => {}, onClose: () => {},
}));

describe("image model and variant settings", () => {
  it("protects the automatic configuration while retaining editable model settings", () => {
    const html = render(true);
    expect(html).toContain('aria-label="Model settings"');
    expect(html).not.toContain("Delete variant");
    expect(html).toContain("Save changes");
    expect(html).toContain("Display name");
    expect(html).toContain("Available to harnesses");
    expect(html).toMatch(/data-expanded="false"[\s\S]*?Advanced[\s\S]*?id="image-profile-alias"/);
  });

  it("uses an explicit creation flag without treating a missing delete callback as a new variant", () => {
    expect(render(false, true)).toContain('aria-label="Create variant"');
    const html = render(false);
    expect(html).toContain('aria-label="Variant settings"');
    expect(html).toContain("Delete variant");
    expect(html).toContain("Save changes");
  });
});
