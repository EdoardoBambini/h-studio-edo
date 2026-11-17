import {describe, expect, it} from "vitest";
import {imageAspectRatios, imageRatio, imageSizesForRatio, imageSizeForRatio, resolveImageProfile} from "./imageProfiles";

describe("image generation dimensions", () => {
  it("resolves both standard and custom native aspect ratios without falling back to square", () => {
    expect(imageRatio({width:512,height:384})).toEqual([4,3]);
    expect(imageRatio({width:640,height:512})).toEqual([5,4]);
    expect(imageRatio()).toEqual([1,1]);
    expect(imageRatio({width:0,height:512})).toEqual([1,1]);
  });
  it("commits a supported explicit size immediately when its default ratio changes", () => {
    expect(imageSizeForRatio([4,3], {width:512,height:512})).toEqual({width:512,height:384});
    expect(imageSizeForRatio([3,4], {width:512,height:384})).toEqual({width:384,height:512});
    for (const ratio of imageAspectRatios) {
      expect(imageSizesForRatio(ratio)).toContainEqual(imageSizeForRatio(ratio,{width:1536,height:1536}));
    }
  });
  it("provides small and large square sizes", () => {
    const sizes = imageSizesForRatio([1, 1]);
    expect(sizes).toContainEqual({width: 256, height: 256});
    expect(sizes).toContainEqual({width: 1024, height: 1024});
  });
  it("keeps both dimensions aligned and preserves the selected ratio", () => {
    for (const ratio of imageAspectRatios) {
      const sizes = imageSizesForRatio(ratio);
      expect(sizes.length).toBeGreaterThan(0);
      for (const size of sizes) {
        expect(imageRatio(size)).toEqual(ratio);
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
