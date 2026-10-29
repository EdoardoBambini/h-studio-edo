import type { AppSnapshot } from "./types";

/** Topology comes from native device capabilities, never the OS name. */
export function memoryPresentation(system: AppSnapshot["system"] | null | undefined) {
  const gpu = system?.gpu;
  const unified = system?.memoryTopology === "unified";
  const dedicated = !unified && gpu?.memoryKind === "dedicated";
  return {
    unified,
    dedicated,
    label: unified ? "Unified memory" : dedicated ? "GPU memory" : "System memory",
    used: dedicated ? gpu.memoryUsedBytes : system?.memoryUsedBytes,
    total: dedicated ? gpu.memoryTotalBytes : system?.memoryTotalBytes,
    description: unified
      ? "CPU + GPU"
      : dedicated ? gpu.name : "System RAM",
  };
}
