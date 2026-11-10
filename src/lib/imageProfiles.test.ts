import {describe, expect, it} from "vitest";
import {imageAspectRatios, imageRatioIndex, imageSizesForRatio, resolveImageProfile} from "./imageProfiles";

describe("image generation dimensions", () => {
  it("provides small and large square sizes", () => {
    const sizes = imageSizesForRatio([1, 1]);
    expect(sizes).toContainEqual({width: 256, height: 256});
    expect(sizes).toContainEqual({width: 1024, height: 1024});
  });
  it("keeps both dimensions aligned and preserves the selected ratio", () => {
    for (const [index, ratio] of imageAspectRatios.entries()) {
      const sizes = imageSizesForRatio(ratio);
      expect(sizes.length).toBeGreaterThan(0);
      for (const size of sizes) {
        expect(imageRatioIndex(size)).toBe(index);
        for (const side of [size.width, size.height]) {
          expect(side % 64).toBe(0);
          expect(side).toBeGreaterThanOrEqual(256);
          expect(side).toBeLessThanOrEqual(1536);
        }
      }
    }
  });
  it("only reuses a legacy model selection when the profile is unambiguous", () => {
    const profile = {id: "one", apiAlias: "image-v1", name: "Image", imageModelId: "model", enabled: true};
    expect(resolveImageProfile("image-profile:image-v1", [profile])).toBe(profile);
    expect(resolveImageProfile("image:model", [profile])).toBe(profile);
    expect(resolveImageProfile("image:model", [])).toBeUndefined();
    expect(resolveImageProfile("image:model", [profile, {...profile, id:"two", apiAlias:"image-v2"}])).toBeUndefined();
  });
});
