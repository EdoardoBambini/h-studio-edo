import type { FitHardware } from "./discovery";
import { memoryPoolPolicy } from "./memoryProtection";
import type { ImageBackend, Settings } from "./types";

const MiB = 1024 ** 2;
const GiB = 1024 ** 3;
const referencePixels = 512 ** 2;

export interface ImageResolution { width: number; height: number }

interface ImagePackage {
  sizeBytes: number | null;
  components: readonly { sizeBytes: number; tensorDataBytes?: number | null }[];
  family?: string | null;
  width?: number | null;
  height?: number | null;
  completeCheckpoint?: boolean | null;
  reason?: string | null;
}

type ImageHardware = Omit<FitHardware, "gpu"> & {
  gpu: (NonNullable<FitHardware["gpu"]> & { memoryAvailableBytes?: number | null }) | null;
};

interface EstimateOptions {
  hardware?: ImageHardware | null;
  backends?: readonly ImageBackend[];
  device?: string;
  protection?: Settings;
  resolution?: ImageResolution | null;
  vulkanDeviceCount?: number;
}

export interface ImageMemoryEstimate {
  diskBytes: number | null;
  weightsBytes: number | null;
  weightsSource: "tensor-data" | "file-proxy" | null;
  workspaceBytes: number | null;
  admissionBytes: number | null;
  estimatedBytes: number | null;
  width: number | null;
  height: number | null;
  ramCapacityBytes: number | null;
  ramAvailableBytes: number | null;
  vramCapacityBytes: number | null;
  vramAvailableBytes: number | null;
  currentHeadroomInsufficient: boolean | null;
  placement: "cpu" | "gpu" | "shared" | "unknown";
  tone: "neutral" | "success" | "warning" | "error";
  label: string;
  reason: string;
}

function positive(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function nonnegative(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function dimensions(width: number | null | undefined, height: number | null | undefined): ImageResolution | null {
  const supported = (side: number | null | undefined): side is number =>
    positive(side) && side >= 256 && side <= 1536 && side % 64 === 0;
  return supported(width) && supported(height) ? { width, height } : null;
}

function workspaceAllowance(
  family: string | null | undefined,
  selected: ImageResolution,
  reference: ImageResolution,
  reserve: number,
): number {
  const pixels = selected.width * selected.height;
  const allowance = Math.ceil(reserve * Math.max(1, pixels / (reference.width * reference.height)));
  if (!/^Stable Diffusion (?:[12](?:\b|\.)|XL\b)/i.test(family || "")) return allowance;

  // The pinned engine's untiled AutoencoderKL decode measured 1,664 MiB of
  // Metal workspace at 512² and 3,744 MiB at 768² for SD 1.5. Use that
  // area-scaled allowance for the classic SD family. When automatic Flash
  // Attention is unavailable, an eight-head full-resolution U-Net with
  // batched classifier-free guidance can materialize f32 attention scores.
  const latentPositions = (selected.width / 8) * (selected.height / 8);
  const decode = pixels * 1664 * MiB / referencePixels;
  const attention = latentPositions ** 2 * 8 * 2 * 4 + pixels * 96 * MiB / referencePixels;
  return Math.ceil(Math.max(allowance, decode, attention));
}

export function estimateImageMemory(model: ImagePackage, options: EstimateOptions = {}): ImageMemoryEstimate {
  const { hardware, backends, protection } = options;
  const reference = dimensions(model.width, model.height);
  const selected = dimensions(options.resolution?.width, options.resolution?.height) ?? reference;
  const diskBytes = positive(model.sizeBytes) ? model.sizeBytes : null;
  const result: ImageMemoryEstimate = {
    diskBytes, weightsBytes: null, weightsSource: null, workspaceBytes: null,
    admissionBytes: null, estimatedBytes: null, width: selected?.width ?? null,
    height: selected?.height ?? null, ramCapacityBytes: null, ramAvailableBytes: null,
    vramCapacityBytes: null, vramAvailableBytes: null, currentHeadroomInsufficient: null,
    placement: "unknown", tone: "neutral", label: "Memory estimate unavailable",
    reason: model.reason || "Select a package with verified file sizes.",
  };
  if (!diskBytes || !model.components.length || model.reason) return result;
  const publishedBytes = model.components.reduce((sum, file) => sum + file.sizeBytes, 0);
  if (publishedBytes !== diskBytes || !model.components.every(file => positive(file.sizeBytes))) return result;

  const tensorBytes = model.components.every(file => positive(file.tensorDataBytes) && file.tensorDataBytes <= file.sizeBytes)
    ? model.components.reduce((sum, file) => sum + file.tensorDataBytes!, 0) : null;
  const weightsBytes = tensorBytes ?? diskBytes;
  // CPU and Metal keep a conservative allowance for expanded parameters.
  // Vulkan reports a separate fit based on stored weights and workspace.
  const complete = model.completeCheckpoint ?? model.components.length === 1;
  const reserve = (complete ? 1536 : 2048) * MiB;
  const admissionBytes = diskBytes * (complete ? 1 : 2) + reserve;
  if (!positive(admissionBytes)) return result;
  const workspaceBytes = reference && selected
    ? workspaceAllowance(model.family, selected, reference, reserve)
    : reserve;
  const estimatedBytes = Math.max(admissionBytes, weightsBytes + workspaceBytes + (complete ? 0 : diskBytes));
  if (!positive(estimatedBytes)) return result;
  const basis = tensorBytes === null ? "Weights use the published file sizes as a proxy." : "Weights use the encoded tensor sizes.";
  const reason = `${basis} The working-buffer allowance covers one image${selected ? ` at ${selected.width} × ${selected.height}` : ""}. The pre-load budget also accounts for parameter expansion. Backend placement, tiling and attention kernels can change actual allocations.`;
  Object.assign(result, {
    weightsBytes, weightsSource: tensorBytes === null ? "file-proxy" : "tensor-data",
    workspaceBytes, admissionBytes, estimatedBytes, reason, label: "Memory estimate",
  });
  if (!hardware || !positive(hardware.memoryTotalBytes)) return result;
  const total = hardware.memoryTotalBytes;
  const ramPolicy = protection && memoryPoolPolicy(protection, "ram", total);
  const ram = ramPolicy ? Math.floor(ramPolicy.limitBytes / MiB) * MiB : total;
  const rawAvailable = nonnegative(hardware.memoryUsedBytes) ? Math.max(0, total - hardware.memoryUsedBytes) : null;
  const ramFree = rawAvailable === null ? null : ramPolicy
    ? Math.min(ram, Math.floor(Math.max(0, rawAvailable - ramPolicy.reserveBytes) / MiB) * MiB)
    : rawAvailable;
  result.ramCapacityBytes = ram;
  result.ramAvailableBytes = ramFree;
  if (!backends?.length || !protection) return result;

  const useGpu = options.device !== "none";
  const useMetal = useGpu && backends.includes("metal");
  const useVulkan = useGpu && backends.includes("vulkan");
  const gpu = hardware.gpu;
  const vramTotal = useVulkan && options.vulkanDeviceCount === 1 && gpu?.memoryKind === "dedicated"
    && positive(gpu.memoryTotalBytes) ? gpu.memoryTotalBytes : null;
  const vramPolicy = vramTotal === null ? undefined : memoryPoolPolicy(protection, "vram", vramTotal);
  const vram = vramPolicy?.limitBytes ?? vramTotal;
  const gpuFree = vramTotal === null || !gpu ? null : nonnegative(gpu.memoryAvailableBytes)
    ? Math.min(gpu.memoryAvailableBytes, vramTotal)
    : nonnegative(gpu.memoryUsedBytes) ? Math.max(0, vramTotal - gpu.memoryUsedBytes) : null;
  const vramFree = vram === null || gpuFree === null ? null
    : Math.min(vram, Math.max(0, gpuFree - (vramPolicy?.reserveBytes ?? 0)));
  result.vramCapacityBytes = vram;
  result.vramAvailableBytes = vramFree;

  const staging = diskBytes + GiB;
  const vulkanAdmission = diskBytes + reserve;
  const vulkanEstimate = Math.max(vulkanAdmission, weightsBytes + workspaceBytes);
  const candidates = [
    ...(useMetal ? [{placement: "shared" as const, capacity: ram, available: ramFree,
      admission: admissionBytes, estimate: estimatedBytes}] : []),
    ...(vram !== null && ram >= staging ? [{placement: "gpu" as const, capacity: vram,
      available: vramFree === null || ramFree === null ? null : ramFree < staging ? 0 : vramFree,
      admission: vulkanAdmission, estimate: vulkanEstimate}] : []),
    ...(backends.includes("cpu") ? [{placement: "cpu" as const, capacity: ram, available: ramFree,
      admission: admissionBytes, estimate: estimatedBytes}] : []),
  ];
  const fit = candidates.find(pool => pool.capacity >= pool.estimate && (pool.available ?? Infinity) >= pool.estimate)
    ?? candidates.find(pool => pool.capacity >= pool.estimate);
  if (fit) {
    const insufficient = fit.available === null ? null : fit.available < fit.estimate;
    const pool = fit.placement === "gpu" ? "VRAM" : fit.placement === "shared" ? "shared memory" : "RAM";
    return {
      ...result, placement: fit.placement, currentHeadroomInsufficient: insufficient,
      admissionBytes: fit.admission, estimatedBytes: fit.estimate,
      reason: fit.placement === "gpu"
        ? `${basis} The estimate covers weights and working buffers${selected ? ` at ${selected.width} × ${selected.height}` : ""}. Vulkan measures and places the components at load time and can use RAM for some of them.`
        : result.reason,
      tone: insufficient ? "warning" : "success",
      label: insufficient ? `Current ${pool} is low` : `Fits ${pool} capacity · estimate`,
    };
  }
  const loadBlocked = (!useVulkan || vram !== null) &&
    candidates.length > 0 && candidates.every(pool => pool.capacity < pool.admission);
  return {
    ...result, tone: loadBlocked ? "error" : "warning",
    label: loadBlocked ? "Exceeds image load budget" : candidates.length ? "May need more memory" : "Memory fit unverified",
  };
}
