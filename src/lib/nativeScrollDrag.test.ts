import { afterEach, describe, expect, it, vi } from "vitest";
import { watchScrollPointer } from "./nativeScrollDrag";
const sample = (y: number, primaryDown = true) => ({
  x: 10,
  y,
  primaryDown,
  physical: false,
});
afterEach(() => vi.useRealTimers());
describe("native scrollbar tracking", () => {
  it("keeps reading beyond DOM cancellation and ends on a native release", async () => {
    vi.useFakeTimers();
    const read = vi
      .fn()
      .mockResolvedValueOnce(sample(10))
      .mockResolvedValueOnce(sample(1000))
      .mockResolvedValueOnce(sample(1200, false));
    const move = vi.fn(),
      release = vi.fn(),
      fail = vi.fn();
    watchScrollPointer(read, move, release, fail);
    await vi.advanceTimersByTimeAsync(100);
    expect(move.mock.calls.map(([position]) => position.y)).toEqual([
      10, 1000, 1200,
    ]);
    expect(release).toHaveBeenCalledOnce();
    expect(fail).not.toHaveBeenCalled();
    expect(read).toHaveBeenCalledTimes(3);
  });
  it("ignores late replies after cancellation and never overlaps IPC", async () => {
    vi.useFakeTimers();
    let resolve!: (value: ReturnType<typeof sample>) => void;
    const read = vi.fn(
      () =>
        new Promise<ReturnType<typeof sample>>((done) => {
          resolve = done;
        })
    );
    const move = vi.fn();
    const stop = watchScrollPointer(read, move, vi.fn(), vi.fn());
    await vi.advanceTimersByTimeAsync(100);
    expect(read).toHaveBeenCalledOnce();
    stop();
    resolve(sample(500));
    await Promise.resolve();
    await vi.advanceTimersByTimeAsync(100);
    expect(move).not.toHaveBeenCalled();
    expect(read).toHaveBeenCalledOnce();
  });
  it("stops once when the native bridge is unavailable", async () => {
    vi.useFakeTimers();
    const read = vi.fn().mockRejectedValue(Error("old process")),
      fail = vi.fn();
    watchScrollPointer(read, vi.fn(), vi.fn(), fail);
    await vi.advanceTimersByTimeAsync(100);
    expect(fail).toHaveBeenCalledOnce();
    expect(read).toHaveBeenCalledOnce();
  });
});
