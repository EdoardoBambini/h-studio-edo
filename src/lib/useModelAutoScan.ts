import { useEffect, useRef } from "react";
import type { ScannedModel } from "./types";

/** Use the same native scan on every OS. Never overlap scans or touch inference. */
export function useModelAutoScan({enabled, active, directories, scan, onScanned}: {
  enabled: boolean; active: boolean; directories: string[];
  scan: () => Promise<ScannedModel[]>; onScanned: (models: ScannedModel[]) => void;
}) {
  const key = JSON.stringify(directories);
  const current = useRef({enabled, key, scan, onScanned});
  const work = useRef({running: false, key: "", last: 0, retry: false, error: "", generation: 0, runGeneration: -1});
  if (current.current.enabled !== enabled || current.current.key !== key) {
    work.current.generation++;
    work.current.retry = enabled;
  }
  current.current = {enabled, key, scan, onScanned};
  const latest = useRef<((force?: boolean) => void) | null>(null);
  useEffect(() => {
    if (!enabled) { latest.current = null; return; }
    const refresh = (force = false) => {
      if (!current.current.enabled) return;
      if (document.hidden) { if (force) work.current.retry = true; return; }
      const state = work.current;
      if (state.running) { if (state.runGeneration !== state.generation) state.retry = true; return; }
      if (!force && !state.retry && Date.now() - state.last < 15_000) return;
      const requestedKey = current.current.key;
      const generation = state.generation;
      state.running = true; state.key = requestedKey; state.runGeneration = generation; state.retry = false;
      void current.current.scan().then(models => {
        if (latest.current && current.current.enabled && generation === state.generation && requestedKey === current.current.key) current.current.onScanned(models);
        state.error = "";
      }).catch(error => {
        // Passive discovery must not create a toast on every provider handoff.
        // File/header problems remain in the native scan log and model metadata.
        const text = String(error);
        if (state.error !== text) console.warn("Automatic model scan:", text);
        state.error = text;
      }).finally(() => {
        state.running = false; state.last = Date.now();
        if (state.retry || generation !== state.generation) {
          state.retry = false; latest.current?.(true);
        }
      });
    };
    latest.current = refresh;
    if (active || work.current.retry || !work.current.last || work.current.key !== key) refresh(true);
    const focus = () => refresh();
    const visibility = () => { if (!document.hidden) refresh(); };
    window.addEventListener("focus", focus);
    document.addEventListener("visibilitychange", visibility);
    const timer = active ? window.setInterval(focus, 15_000) : undefined;
    return () => {
      if (latest.current === refresh) latest.current = null;
      window.removeEventListener("focus", focus);
      document.removeEventListener("visibilitychange", visibility);
      clearInterval(timer);
    };
  }, [enabled, active, key]);
}
