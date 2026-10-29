export interface NativePointerSample {
  x: number;
  y: number;
  primaryDown: boolean;
  physical: boolean;
}

/** One outstanding request, only while dragging; never a background input monitor. */
export function watchScrollPointer(
  read: () => Promise<NativePointerSample>,
  onSample: (sample: NativePointerSample) => void,
  onRelease: () => void,
  onUnavailable: () => void
) {
  let stopped = false;
  let timer: ReturnType<typeof setTimeout>;
  const poll = async () => {
    try {
      const sample = await read();
      if (stopped) return;
      if (
        !sample ||
        !Number.isFinite(sample.x) ||
        !Number.isFinite(sample.y) ||
        typeof sample.primaryDown !== "boolean"
      )
        throw Error("Native pointer unavailable");
      onSample(sample);
      if (!sample.primaryDown) {
        stopped = true;
        onRelease();
        return;
      }
      timer = setTimeout(() => void poll(), 20);
    } catch {
      if (!stopped) {
        stopped = true;
        onUnavailable();
      }
    }
  };
  void poll();
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}
