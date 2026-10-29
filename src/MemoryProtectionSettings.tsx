import { Field, Panel, Select } from "./ui";
import type { AppSnapshot, Settings } from "./lib/types";
import { memoryPresentation } from "./lib/memory";

const RAM_RESERVES = [512, 1024, 2048, 4096, 8192, 12288, 16384];
const RAM_LIMITS = [4096, 8192, 12288, 16384, 24576, 32768, 49152, 65536, 98304, 131072];
const VRAM_RESERVES = [128, 256, 512, 1024, 2048, 4096, 8192];
const VRAM_LIMITS = [2048, 4096, 6144, 8192, 10240, 12288, 16384, 20480, 24576, 32768, 49152, 65536, 81920, 98304];
const label = (value: number) => value < 1024 ? `${value} MiB` : `${value / 1024} GiB`;

function MemorySelect({ id, value, choices, onChange }: {
  id: string; value: number; choices: number[]; onChange: (value: number) => void;
}) {
  return <Select id={id} value={value} onChange={event => onChange(Number(event.target.value))}>
    <option value={0}>Automatic</option>
    {value !== 0 && !choices.includes(value) && <option value={value}>{label(value)}</option>}
    {choices.map(value => <option key={value} value={value}>{label(value)}</option>)}
  </Select>;
}

export function MemoryProtectionSettings({ settings, system, onChange }: {
  settings: Settings;
  system: AppSnapshot["system"] | null | undefined;
  onChange: (settings: Settings) => void;
}) {
  const memory = memoryPresentation(system);
  const set = (field: "memoryReserveMib" | "runnerMemoryLimitMib" | "vramReserveMib" | "runnerVramLimitMib", value: number) => onChange({...settings, [field]: value});
  return <Panel title="Memory protection" icon="shield" className="memory-protection-panel">
    <div className="panel-body">
      {memory.dedicated && <section className="memory-protection-group" aria-label="GPU memory protection">
        <h3>GPU memory</h3>
        <div className="two-col-fields">
          <Field label="VRAM reserve" help="Stop if free video memory falls below this margin. Automatic leaves 1 GiB, capped at a quarter on small GPUs.">
            <MemorySelect id="vram-memory-reserve" value={settings.vramReserveMib ?? 0} choices={VRAM_RESERVES} onChange={value => set("vramReserveMib", value)} />
          </Field>
          <Field label="GPU memory limit" help="Includes other apps on the GPU used by the runner. Automatic uses total VRAM minus the reserve.">
            <MemorySelect id="runner-vram-limit" value={settings.runnerVramLimitMib ?? 0} choices={VRAM_LIMITS} onChange={value => set("runnerVramLimitMib", value)} />
          </Field>
        </div>
        {(system?.gpu?.memoryUsedBytes == null || !system.gpu.memoryTotalBytes) && <p className="form-help">VRAM monitoring is unavailable for this GPU. These thresholds apply when the driver provides memory measurements.</p>}
      </section>}
      <section className="memory-protection-group" aria-label={memory.unified ? "Unified memory protection" : "System RAM protection"}>
        {memory.dedicated && <h3>System RAM</h3>}
        {memory.unified && <p className="form-help memory-topology-note">CPU and GPU share one memory pool. These limits cover both.</p>}
        <div className="two-col-fields">
          <Field label={memory.unified ? "Unified memory reserve" : "System RAM reserve"} help="Stop an active model if available system memory falls below this margin. Automatic leaves 10%, with a 2 GiB minimum capped at a quarter of total memory.">
            <MemorySelect id="system-memory-reserve" value={settings.memoryReserveMib ?? 0} choices={RAM_RESERVES} onChange={value => set("memoryReserveMib", value)} />
          </Field>
          <Field label={memory.unified ? "Runner memory limit" : "Runner RAM limit"} help="Counts each runner process once. Automatic uses total system memory minus the reserve.">
            <MemorySelect id="runner-memory-limit" value={settings.runnerMemoryLimitMib ?? 0} choices={RAM_LIMITS} onChange={value => set("runnerMemoryLimitMib", value)} />
          </Field>
        </div>
      </section>
      {(!system || system.memoryTopology === "unknown" || !system.memoryTopology) && <p className="form-help">GPU memory type is unavailable. RAM protection remains active.</p>}
      <p className="form-help memory-protection-note">The runner stops when a threshold is crossed and shows the reason. Brief spikes can occur between checks.</p>
    </div>
  </Panel>;
}
