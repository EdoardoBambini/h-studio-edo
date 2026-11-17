export interface ImageSize { width: number; height: number }

export interface ImageProfile {
  isDefault?: boolean;
  id: string;
  apiAlias: string;
  name: string;
  imageModelId: string;
  enabled: boolean;
  imageSize?: ImageSize | null;
}

export const IMAGE_PROFILE_PREFIX = "image-profile:";
export const LEGACY_IMAGE_MODEL_PREFIX = "image:";

export const imageAspectRatios = [[1, 1], [4, 3], [3, 4], [3, 2], [2, 3], [16, 9], [9, 16], [2, 1], [1, 2]] as const;

export function imageSizesForRatio([width, height]: (typeof imageAspectRatios)[number]): ImageSize[] {
  const sizes: ImageSize[] = [];
  for (let unit = 64; unit * Math.max(width, height) <= 1536; unit += 64) {
    if (unit * Math.min(width, height) < 256) continue;
    if (width === height && unit % 256 !== 0) continue;
    sizes.push({width: width * unit, height: height * unit});
  }
  return sizes;
}

export function imageRatioIndex(size?: ImageSize | null) {
  if (!size) return 0;
  return Math.max(0, imageAspectRatios.findIndex(([w, h]) => size.width * h === size.height * w));
}

export function imageSizeLabel(size: ImageSize) {
  return `${size.width} × ${size.height}`;
}

/** Changing ratio commits a real supported size, never a transient UI-only choice. */
export function imageSizeForRatio(ratio: (typeof imageAspectRatios)[number], previous?: ImageSize | null): ImageSize {
  const choices = imageSizesForRatio(ratio);
  const previousSide = Math.max(previous?.width || 512, previous?.height || 512);
  return choices.reduce((best, size) => Math.abs(Math.max(size.width, size.height) - previousSide)
    < Math.abs(Math.max(best.width, best.height) - previousSide) ? size : best);
}

export function sameImageSize(a?: ImageSize | null, b?: ImageSize | null) {
  return a?.width === b?.width && a?.height === b?.height;
}

export function resolveImageProfile(alias: string, profiles: readonly ImageProfile[]) {
  if (alias.startsWith(IMAGE_PROFILE_PREFIX)) return profiles.find(profile => profile.apiAlias === alias.slice(IMAGE_PROFILE_PREFIX.length));
  if (!alias.startsWith(LEGACY_IMAGE_MODEL_PREFIX)) return undefined;
  const candidates = profiles.filter(profile => profile.imageModelId === alias.slice(LEGACY_IMAGE_MODEL_PREFIX.length));
  return candidates.length === 1 ? candidates[0] : undefined;
}
