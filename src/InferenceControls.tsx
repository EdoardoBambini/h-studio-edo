import { useEffect, useState } from "react";
import { api, isNative } from "./lib/bridge";
import { Select } from "./ui";
import { runtimeAutoLabel, runtimeInheritedLabel, runtimeSelectionAvailable, resolveRuntimeSelection, runtimeSelectionIdentities, type RuntimeDeviceReport } from "./lib/runtimeDevices";

const pending = new Map<string, Promise<RuntimeDeviceReport>>();

// Concurrent profile/settings controls share the read-only probe. A remount or
// window focus rechecks hardware. The owner reuses active-runtime results;
// isolated synthetic checks never open a user's model or expose a provider.
function readDevices(key: string) {
  const current = pending.get(key);
  if (current) return current;
  const request = api.runtimeDevices().finally(() => { pending.delete(key); });
  pending.set(key, request);
  return request;
}

export function useRuntimeDevices(configurationKey: string, enabled = true) {
  const [state, setState] = useState<{key: string; report: RuntimeDeviceReport | null; error: string}>({key: configurationKey, report: null, error: ""});
  useEffect(() => {
    if (!enabled || !isNative()) return;
    setState({key: configurationKey, report: null, error: ""});
    let active = true, busy = false, last = 0;
    const update = () => {
      if (busy || Date.now() - last < 30000) return;
      busy = true; last = Date.now();
      void readDevices(configurationKey).then(report => { if (active) setState({key: configurationKey, report, error: ""}); })
        .catch(() => { if (active) setState({key: configurationKey, report: null, error: "Device detection is unavailable. Auto still uses the provider’s device selection."}); })
        .finally(() => {busy = false;});
    };
    update(); window.addEventListener("focus", update);
    return () => {active = false; window.removeEventListener("focus", update);};
  }, [configurationKey, enabled]);
  return enabled && state.key === configurationKey ? {report: state.report, error: state.error} : {report: null, error: ""};
}

export function GpuLayersSelect({id, value, onChange, disabled, inherit, inheritLabel}: {
  id: string; value: string; onChange: (value: string) => void; disabled?: boolean; inherit?: string; inheritLabel?: string;
}) {
  const inherited = inherit === "all" ? "All" : inherit === "auto" ? "Auto" : inherit;
  return <Select id={id} aria-label={id.startsWith("draft") ? "Draft GPU layers" : "GPU layers"} value={value} disabled={disabled}
    onChange={event => onChange(event.target.value)} custom={{min: 0, max: 2147483647, step: 1, placeholder: "Layers"}}>
    {inherit !== undefined && <option value="">{inheritLabel || `Provider default (${inherited})`}</option>}
    <option value="all">All</option><option value="auto">Auto</option>
  </Select>;
}

export function DeviceSelect({id, value, identities, onChange, disabled, inherit, inheritIdentities, configurationKey = "", report: suppliedReport, error: suppliedError}: {
  id: string; value: string; identities?: string[]; onChange: (value: string, identities: string[]) => void; disabled?: boolean; inherit?: string; inheritIdentities?: string[]; configurationKey?: string;
  report?: RuntimeDeviceReport | null; error?: string;
}) {
  const own = useRuntimeDevices(configurationKey, suppliedReport === undefined);
  const report = suppliedReport === undefined ? own.report : suppliedReport;
  const error = suppliedReport === undefined ? own.error : suppliedError;
  const devices = report?.devices || [];
  const resolved = resolveRuntimeSelection(report, value, identities);
  const inherited = resolveRuntimeSelection(report, inherit ?? "", inheritIdentities);
  const selection = resolved ?? "__unavailable_device_identity__";
  const saved = selection && selection !== "none" && !devices.some(device => device.id === selection);
  return <div className="inference-device-select">
    <Select id={id} aria-label={id === "default-device" ? "Default device" : id.startsWith("draft") ? "Draft device" : "Device"} value={selection} disabled={disabled}
      onChange={event => onChange(event.target.value, runtimeSelectionIdentities(report, event.target.value))}>
      <option value="">{inherit !== undefined ? `Provider default (${inherited === null ? "Unavailable" : runtimeInheritedLabel(report, inherited)})` : runtimeAutoLabel(report)}</option>
      <option value="none">CPU only</option>
      {devices.map(device => <option key={device.id} value={device.id} disabled={device.verification === "failed"}>{device.name} · {device.id}{device.verification === "failed" ? " · Verification failed" : ""}</option>)}
      {saved && <option value={selection} disabled={!report || resolved === null || !runtimeSelectionAvailable(report, selection)}>{value} · {resolved === null ? "Unavailable" : report ? runtimeSelectionAvailable(report, selection) ? "Multiple devices" : "Unavailable" : "Saved selection"}</option>}
    </Select>
    {(error || report?.warning) && <span className="form-help" role="status">{error || report?.warning}</span>}
  </div>;
}
