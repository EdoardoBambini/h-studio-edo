import {useEffect, useRef, useState} from "react";
import type {McpIntegration} from "./integrations";

/** Only monitor connections whose details the user is viewing. Probes never
 * execute a tool or start OAuth, and are suspended while settings are changing. */
export function useIntegrationProbes({enabled, items, ids, probe, onUpdate}: {
  enabled: boolean; items: McpIntegration[]; ids: string[];
  probe: (id: string) => Promise<McpIntegration>;
  onUpdate: (item: McpIntegration) => void;
}) {
  const latest = useRef({items, probe, onUpdate});
  latest.current = {items, probe, onUpdate};
  const inFlight = useRef(new Set<string>());
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const [checking, setChecking] = useState<Record<string, boolean>>({});
  const key = JSON.stringify([...new Set(ids)].sort().map(id => {
    const item = items.find(item => item.id === id);
    return item ? [id, item.enabled, item.transport, item.url, item.command, item.args, item.cwd, item.hasSecret, item.envNames, item.headerNames] : [id];
  }));
  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    const ids = (JSON.parse(key) as unknown[][]).map(value => String(value[0]));
    const run = async (id: string) => {
      const item = latest.current.items.find(item => item.id === id);
      if (disposed || document.hidden || !item?.enabled || item.status === "needsAuth" || inFlight.current.has(id)) return;
      inFlight.current.add(id);
      setChecking(current => ({...current, [id]: true}));
      try {
        const updated = await latest.current.probe(id);
        if (!disposed && JSON.stringify(updated) !== JSON.stringify(item)) latest.current.onUpdate(updated);
      } catch (error) {
        if (!disposed) latest.current.onUpdate({...item, status: "error", error: error instanceof Error ? error.message : String(error), tools: []});
      } finally {
        inFlight.current.delete(id);
        if (mounted.current) setChecking(current => ({...current, [id]: false}));
      }
    };
    const check = () => { for (const id of ids) void run(id); };
    // Readiness checks run on opening, returning to the window and periodically.
    check();
    const timer = window.setInterval(check, 15_000);
    window.addEventListener("focus", check);
    document.addEventListener("visibilitychange", check);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      window.removeEventListener("focus", check);
      document.removeEventListener("visibilitychange", check);
    };
  }, [enabled, key]);
  // A closed/suspended view never displays a stale spinner. A reopening will
  // probe on the next tick if its previous request is still finishing.
  return Object.fromEntries(ids.map(id => [id, enabled && inFlight.current.has(id) && !!checking[id]]));
}
