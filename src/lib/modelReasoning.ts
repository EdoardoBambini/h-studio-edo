export function supportedReasoningEffort(
  levels: readonly string[] | null | undefined,
  effort: string | null | undefined
): string | null {
  return effort && levels?.includes(effort) ? effort : null;
}
