import { useEffect, useRef } from "react";

/** Metadata reads only. Never wrap an install, sign-in, download or inference. */
export function automaticReadDelay(attempt: number): number {
  return Math.min(60_000, 5_000 * 2 ** Math.min(4, Math.max(0, attempt)));
}
export function canRetryRead(error: string): boolean {
  // A focus check still allows recovery after credentials/configuration change.
  return !/\b(400|401|403|404|422)\b|invalid|unsupported|not supported|permission denied|not found|not configured|disabled|removed/i.test(error);
}

export function useAutomaticReadRetry({enabled = true, identity, error, pending, retry}: {
  enabled?: boolean; identity: string; error: string | null | undefined;
  pending: boolean; retry: () => void | Promise<unknown>;
}) {
  const action = useRef(retry), attempts = useRef(0), last = useRef(0), previous = useRef(identity), running = useRef(false);
  action.current = retry;
  useEffect(() => {
    if (previous.current !== identity) { previous.current = identity; attempts.current = 0; last.current = 0; }
    if (!pending && !error) attempts.current = 0;
    if (!enabled || !error || pending) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const schedule = () => {
      if (alive && canRetryRead(error)) timer = setTimeout(() => void check(false), automaticReadDelay(attempts.current));
    };
    const check = async (focus: boolean) => {
      if (!alive || document.hidden || running.current || (focus && Date.now() - last.current < 1000)) { if (!focus) schedule(); return; }
      if (timer) clearTimeout(timer);
      last.current = Date.now(); attempts.current++; running.current = true;
      try { await action.current(); } catch { /* The read owns its error state. */ }
      finally { running.current = false; }
      schedule();
    };
    const focus = () => { void check(true); };
    schedule(); window.addEventListener("focus", focus); document.addEventListener("visibilitychange", focus);
    return () => { alive = false; if (timer) clearTimeout(timer); window.removeEventListener("focus", focus); document.removeEventListener("visibilitychange", focus); };
  }, [identity, enabled, error, pending]);
}
