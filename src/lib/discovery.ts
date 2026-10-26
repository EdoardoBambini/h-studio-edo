import type { HubFile, HubModel } from "./types";

const GiB = 1024 ** 3;
export interface FitHardware {
  os: string;
  memoryTotalBytes: number;
  memoryUsedBytes: number;
  gpu: {
    memoryTotalBytes: number | null;
    memoryUsedBytes: number | null;
  } | null;
}
export interface ModelFit {
  tone: "success" | "warning" | "error" | "neutral";
  label: string;
  reason: string;
  estimatedBytes: number | null;
  contextAllowanceBytes: number | null;
}
function gib(value: number) {
  return `${(value / GiB).toFixed(1)} GiB`;
}

/** A disclosed sizing allowance, not an architecture or speed prediction. */
export function modelFit(
  file: Pick<HubFile, "sizeBytes" | "isAuxiliary" | "unsupportedReason">,
  hardware: FitHardware | null,
  contextSize: number,
  gpuLayers = "all"
): ModelFit {
  if (file.unsupportedReason)
    return {
      tone: "neutral",
      label: "Import required",
      reason: file.unsupportedReason,
      estimatedBytes: null,
      contextAllowanceBytes: null,
    };
  if (file.isAuxiliary)
    return {
      tone: "neutral",
      label: "Auxiliary",
      reason:
        "Used together with a compatible primary model. Its memory must be added to the primary model's budget.",
      estimatedBytes: null,
      contextAllowanceBytes: null,
    };
  if (
    !file.sizeBytes ||
    file.sizeBytes <= 0 ||
    !Number.isFinite(file.sizeBytes)
  )
    return {
      tone: "neutral",
      label: "Size unavailable",
      reason:
        "The publisher has not provided enough information for a memory estimate.",
      estimatedBytes: null,
      contextAllowanceBytes: null,
    };
  if (!hardware?.memoryTotalBytes)
    return {
      tone: "neutral",
      label: "Hardware unavailable",
      reason:
        "Open the desktop app to compare this file with local RAM and GPU memory.",
      estimatedBytes: null,
      contextAllowanceBytes: null,
    };
  const context =
    Number.isFinite(contextSize) && contextSize > 0 ? contextSize : 32768;
  const contextAllowanceBytes = Math.max(GiB, (context / 32768) * 2 * GiB);
  const estimatedBytes = Math.ceil(
    file.sizeBytes * 1.1 + GiB + contextAllowanceBytes
  );
  const ram = Math.max(
    0,
    hardware.memoryTotalBytes -
      hardware.memoryUsedBytes -
      Math.max(2 * GiB, hardware.memoryTotalBytes * 0.05)
  );
  // Apple GPU and CPU use the same memory pool. Never add a reported GPU pool to RAM.
  const sharedMemory = /mac|darwin/i.test(hardware.os);
  const gpuEnabled = gpuLayers !== "0";
  const gpuTotal =
    !sharedMemory && gpuEnabled ? hardware.gpu?.memoryTotalBytes || 0 : 0;
  const gpuUsed = hardware.gpu?.memoryUsedBytes;
  const vram =
    gpuTotal && gpuUsed != null
      ? Math.max(0, gpuTotal - gpuUsed - Math.max(0.5 * GiB, gpuTotal * 0.05))
      : null;
  const basis = `Approx. ${gib(
    estimatedBytes
  )}: file × 1.10, 1 GiB buffers, ${gib(
    contextAllowanceBytes
  )} context allowance at ${context.toLocaleString(
    "en-US"
  )} tokens. Available RAM budget ${gib(ram)}${
    vram !== null ? `; VRAM budget ${gib(vram)}` : ""
  }. `;
  const limits =
    "This is a rough allowance, not a measured KV-cache requirement or a speed estimate. Architecture, draft models, cache precision and other processes can change actual usage. Current loaded models are included in memory use.";
  if (vram !== null && estimatedBytes <= vram)
    return {
      tone: "success",
      label: "Likely GPU memory fit",
      reason: basis + limits,
      estimatedBytes,
      contextAllowanceBytes,
    };
  if (!gpuTotal && estimatedBytes <= ram)
    return {
      tone: "success",
      label: sharedMemory ? "Likely shared-memory fit" : "Likely RAM fit",
      reason:
        basis +
        (sharedMemory
          ? "The Metal allocation limit is not measured. "
          : "GPU fit cannot be assessed without VRAM telemetry. ") +
        limits,
      estimatedBytes,
      contextAllowanceBytes,
    };
  if (estimatedBytes <= ram + (vram || 0))
    return {
      tone: "warning",
      label: gpuTotal ? "RAM / offload may be needed" : "Memory fit uncertain",
      reason:
        basis +
        "Full GPU offload is not established. Consider a smaller quantization or context. " +
        limits,
      estimatedBytes,
      contextAllowanceBytes,
    };
  return {
    tone: "error",
    label: "Likely too large right now",
    reason:
      basis +
      "This exceeds the current memory budget. Free memory, choose a smaller file or reduce context. " +
      limits,
    estimatedBytes,
    contextAllowanceBytes,
  };
}

export function quantization(name: string): string | null {
  return (
    name
      .match(
        /(?:^|[.\/_-])((?:IQ[1-4]_[A-Z0-9_]+|Q[2-8](?:_K(?:_[A-Z])?|_[0-9])?|BF16|F16|F32|MXFP4))(?=[.\/_-]|$)/i
      )?.[1]
      .toUpperCase() || null
  );
}

export function mergeRepositories(
  previous: HubModel[],
  incoming: HubModel[]
): HubModel[] {
  const seen = new Set(previous.map((model) => model.id));
  return [
    ...previous,
    ...incoming.filter((model) => {
      if (seen.has(model.id)) return false;
      seen.add(model.id);
      return true;
    }),
  ];
}

/** Invalidates work immediately on input changes, before the debounce finishes. */
export class LatestRequest {
  private controller: AbortController | null = null;
  begin(): AbortSignal {
    this.controller?.abort();
    this.controller = new AbortController();
    return this.controller.signal;
  }
  cancel() {
    this.controller?.abort();
    this.controller = null;
  }
}
