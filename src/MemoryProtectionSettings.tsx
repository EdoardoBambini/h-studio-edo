import { Button, ControlHint, Field, LockedSection, Panel, Select, Switch } from "./ui";
import type { AppSnapshot, Settings } from "./lib/types";
import { memoryPresentation } from "./lib/memory";

const RAM_RESERVES = [512, 1024, 2048, 4096, 8192, 12288, 16384];
const RAM_LIMITS = [4096, 8192, 12288, 16384, 24576, 32768, 49152, 65536, 98304, 131072];
const VRAM_RESERVES = [128, 256, 512, 1024, 2048, 4096, 8192];
const VRAM_LIMITS = [2048, 4096, 6144, 8192, 10240, 12288, 16384, 20480, 24576, 32768, 49152, 65536, 81920, 98304];
const label = (value: number) => value < 1024 ? `${value} MiB` : `${value / 1024} GiB`;

function MemorySelect({ id, value, choices, onChange, disabledReason }: {
  id: string; value: number; choices: number[]; onChange: (value: number) => void;
  disabledReason?: string;
}) {
  return <ControlHint reason={disabledReason || ""}><Select id={id} disabled={!!disabledReason} value={value} custom={{suffix: "MiB", min: id.includes("limit") ? 256 : 1, max: 1048576}} onChange={event => onChange(Number(event.target.value))}>
    <option value={0}>Auto</option>
    {choices.map(value => <option key={value} value={value}>{label(value)}</option>)}
  </Select></ControlHint>;
}

export function MemoryProtectionSettings({ settings, system, onChange, disabledReason, vramReserveBlockedReason, ramFitBlockedReason, vramFitBlockedReason, protectionBlockedReason }: {
  settings: Settings;
  system: AppSnapshot["system"] | null | undefined;
  onChange: (settings: Settings) => void;
  disabledReason?: string;
  vramReserveBlockedReason?: string;
  ramFitBlockedReason?: string;
  vramFitBlockedReason?: string;
  protectionBlockedReason?: string;
}) {
  const memory = memoryPresentation(system);
  const enabled = settings.memoryProtectionEnabled !== false;
  const toggleReason = disabledReason || protectionBlockedReason;
  const toggle = () => onChange({...settings, memoryProtectionEnabled: !enabled});
  const set = (field: "memoryReserveMib" | "runnerMemoryLimitMib" | "vramReserveMib" | "runnerVramLimitMib", value: number) => onChange({...settings, [field]: value});
  return <Panel title="Memory protection" icon="shield" className="memory-protection-panel"
    action={<Switch label="Memory protection" checked={enabled} disabled={!!toggleReason} disabledReason={toggleReason} onChange={toggle}/>}>
    <div className="panel-body">
      <LockedSection locked={!enabled} title="Memory protection disabled"
        reason="Memory-based recovery and protective stops are disabled. Model loading and idle unloading still apply. System and GPU driver limits remain in effect."
        action={<Button disabled={!!toggleReason} disabledReason={toggleReason} onClick={toggle}>Enable</Button>}>
      <p className="form-help memory-topology-note">Auto leaves extra headroom when loading models. Under memory pressure, hStudio releases models first; the provider stops if memory remains critical or cannot be recovered.</p>
      {memory.dedicated && <section className="memory-protection-group" aria-label="GPU memory protection">
        <h3>GPU memory</h3>
        <div className="two-col-fields">
          <Field label="VRAM reserve" help="Minimum free VRAM to preserve. Auto leaves 1 GiB, capped at a quarter of total memory.">
            <MemorySelect id="vram-memory-reserve" disabledReason={disabledReason || vramReserveBlockedReason || vramFitBlockedReason} value={settings.vramReserveMib ?? 0} choices={VRAM_RESERVES} onChange={value => set("vramReserveMib", value)} />
          </Field>
          <Field label="GPU memory limit" help="Maximum total VRAM usage, including the desktop and other applications. Auto uses total VRAM minus the reserve.">
            <MemorySelect id="runner-vram-limit" disabledReason={disabledReason || vramFitBlockedReason} value={settings.runnerVramLimitMib ?? 0} choices={VRAM_LIMITS} onChange={value => set("runnerVramLimitMib", value)} />
          </Field>
        </div>
        {(system?.gpu?.memoryUsedBytes == null || !system.gpu.memoryTotalBytes) && <p className="form-help">VRAM monitoring is unavailable for this GPU. These thresholds apply when the driver provides memory measurements.</p>}
      </section>}
      <section className="memory-protection-group" aria-label={memory.unified ? "Unified memory protection" : "System RAM protection"}>
        {memory.dedicated && <h3>System RAM</h3>}
        {memory.unified && <p className="form-help memory-topology-note">CPU and GPU share one memory pool. These limits cover both.</p>}
        <div className="two-col-fields">
          <Field label={memory.unified ? "Unified memory reserve" : "System RAM reserve"} help="Minimum free RAM to preserve. Auto leaves 10% with a 2 GiB minimum capped at a quarter of total memory.">
            <MemorySelect id="system-memory-reserve" disabledReason={disabledReason || ramFitBlockedReason} value={settings.memoryReserveMib ?? 0} choices={RAM_RESERVES} onChange={value => set("memoryReserveMib", value)} />
          </Field>
          <Field label={memory.unified ? "Provider memory limit" : "Provider RAM limit"} help="Maximum RAM used by the provider and its model processes. Auto allows 75% of the first 16 GiB of RAM and 85% of the rest, capped at total RAM minus the reserve.">
            <MemorySelect id="runner-memory-limit" disabledReason={disabledReason || ramFitBlockedReason} value={settings.runnerMemoryLimitMib ?? 0} choices={RAM_LIMITS} onChange={value => set("runnerMemoryLimitMib", value)} />
          </Field>
        </div>
      </section>
      {enabled && (!system || system.memoryTopology === "unknown" || !system.memoryTopology) && <p className="form-help">GPU memory type is unavailable. RAM protection remains active.</p>}
      </LockedSection>
    </div>
  </Panel>;
}
