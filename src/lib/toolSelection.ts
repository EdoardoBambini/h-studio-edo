export type ToolSelectionState = "all" | "none" | "mixed";

export function toolSelectionState<Key extends string>(config: Readonly<Record<Key, boolean>>, keys: readonly Key[]): ToolSelectionState {
  const enabled = keys.filter(key => config[key]).length;
  return enabled === 0 ? "none" : enabled === keys.length ? "all" : "mixed";
}

/** A single configuration patch, leaving permissions and other settings alone. */
export function toggleToolSelection<Key extends string>(config: Readonly<Record<Key, boolean>>, keys: readonly Key[]): Record<Key, boolean> {
  const enabled = toolSelectionState(config, keys) !== "all";
  return Object.fromEntries(keys.map(key => [key, enabled])) as Record<Key, boolean>;
}
