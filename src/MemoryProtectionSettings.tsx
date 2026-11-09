import { ControlHint, Field, Panel, Select } from "./ui";
import type { AppSnapshot, MemoryProtectionMode, Settings } from "./lib/types";
import { memoryPresentation } from "./lib/memory";
import { MEMORY_MODE_DESCRIPTIONS, MEMORY_MODE_LABELS, MEMORY_PROTECTION_MODES, memoryPoolPolicy } from "./lib/memoryProtection";

const RAM_RESERVES = [512, 1024, 2048, 4096, 8192, 12288, 16384];
const RAM_LIMITS = [4096, 8192, 12288, 16384, 24576, 32768, 49152, 65536, 98304, 131072];
const VRAM_RESERVES = [128, 256, 512, 1024, 2048, 4096, 8192];
const VRAM_LIMITS = [2048, 4096, 6144, 8192, 10240, 12288, 16384, 20480, 24576, 32768, 49152, 65536, 81920, 98304];
const label = (value: number) => value < 1024 ? `${value} MiB` : `${value / 1024} GiB`;
const budgetLabel = (bytes: number) => bytes >= 1024 ** 3
  ? `${new Intl.NumberFormat(undefined, {maximumFractionDigits: 1}).format(bytes / 1024 ** 3)} GiB`
  : `${new Intl.NumberFormat(undefined, {maximumFractionDigits: 0}).format(bytes / 1024 ** 2)} MiB`;

function MemorySelect({ id, value, choices, onChange, disabledReason }: {
  id: string; value: number; choices: number[]; onChange: (value: number) => void;
  disabledReason?: string;
}) {
  return <ControlHint reason={disabledReason || ""}><Select id={id} disabled={!!disabledReason} value={value} custom={{suffix: "MiB", min: id.includes("limit") ? 256 : 1, max: 1048576}} onChange={event => onChange(Number(event.target.value))}>
    <option value={0}>Auto</option>
    {choices.map(value => <option key={value} value={value}>{label(value)}</option>)}
  </Select></ControlHint>;
}

export function MemoryProtectionSettings({ settings, system, onChange, disabledReason, vramReserveBlockedReason, ramFitBlockedReason, vramFitBlockedReason, modeBlockedReasons = {} }: {
  settings: Settings;
  system: AppSnapshot["system"] | null | undefined;
  onChange: (settings: Settings) => void;
  disabledReason?: string;
  vramReserveBlockedReason?: string;
  ramFitBlockedReason?: string;
  vramFitBlockedReason?: string;
  modeBlockedReasons?: Partial<Record<MemoryProtectionMode, string>>;
}) {
  const memory = memoryPresentation(system);
  const mode = settings.memoryProtectionMode || "balanced";
  const custom = mode === "custom";
  const ram = memoryPoolPolicy(settings, "ram", system?.memoryTotalBytes);
  const vram = memory.dedicated ? memoryPoolPolicy(settings, "vram", system?.gpu?.memoryTotalBytes) : undefined;
  const set = (field: "memoryReserveMib" | "runnerMemoryLimitMib" | "vramReserveMib" | "runnerVramLimitMib", value: number) => onChange({...settings, [field]: value});
  const descriptions = Object.fromEntries(MEMORY_PROTECTION_MODES.map(value => [value, modeBlockedReasons[value] || MEMORY_MODE_DESCRIPTIONS[value]]));
  return <Panel title="Memory protection" icon="shield" className="memory-protection-panel"
    action={<ControlHint reason={disabledReason || ""}><Select id="memory-protection-mode" aria-label="Memory protection mode" fitContent menuClassName="memory-protection-mode-menu"
      disabled={!!disabledReason} value={mode} optionDescriptions={descriptions}
      onChange={event => onChange({...settings, memoryProtectionMode: event.target.value as MemoryProtectionMode})}>
      {MEMORY_PROTECTION_MODES.map(value => <option key={value} value={value} disabled={value !== mode && !!modeBlockedReasons[value]}>{MEMORY_MODE_LABELS[value]}</option>)}
    </Select></ControlHint>}>
    <div className="panel-body">
      <p className="form-help memory-mode-description">{MEMORY_MODE_DESCRIPTIONS[mode]}.</p>
      {mode === "off" ? <p className="form-help memory-protection-explanation">The runtime still applies system and GPU driver limits.</p> : <>
      {!custom && <div className="memory-preset-budgets">
        <div className="memory-preset-budget">
          <span>{memory.unified ? "Provider memory load budget" : "Provider RAM load budget"}</span>
          <strong>{ram ? budgetLabel(ram.limitBytes) : "Unavailable"}</strong>
          <small>{ram ? `${budgetLabel(ram.reserveBytes)} reserved for the system` : "Waiting for system memory information"}</small>
        </div>
        {memory.dedicated && <div className="memory-preset-budget">
          <span>Total VRAM load budget</span>
          <strong>{vram ? budgetLabel(vram.limitBytes) : "Unavailable"}</strong>
          <small>{vram ? `${budgetLabel(vram.reserveBytes)} VRAM reserved` : "Waiting for GPU memory information"}</small>
        </div>}
      </div>}
      {custom && <>
      {memory.dedicated && <section className="memory-protection-group" aria-label="GPU memory protection">
        <h3>GPU memory</h3>
        <div className="two-col-fields">
          <Field label="VRAM reserve" help="Free VRAM to leave when loading a model. Auto leaves 1 GiB, capped at a quarter of total memory.">
            <MemorySelect id="vram-memory-reserve" disabledReason={disabledReason || vramReserveBlockedReason || vramFitBlockedReason} value={settings.vramReserveMib ?? 0} choices={VRAM_RESERVES} onChange={value => set("vramReserveMib", value)} />
          </Field>
          <Field label="Total VRAM load limit" help="Total VRAM budget at load time, including the desktop and other applications. Auto uses total VRAM minus the reserve.">
            <MemorySelect id="runner-vram-limit" disabledReason={disabledReason || vramFitBlockedReason} value={settings.runnerVramLimitMib ?? 0} choices={VRAM_LIMITS} onChange={value => set("runnerVramLimitMib", value)} />
          </Field>
        </div>
        {(system?.gpu?.memoryUsedBytes == null || !system.gpu.memoryTotalBytes) && <p className="form-help">Live VRAM usage is unavailable. Loading uses the memory information reported by the runtime.</p>}
      </section>}
      <section className="memory-protection-group" aria-label={memory.unified ? "Unified memory protection" : "System RAM protection"}>
        {memory.dedicated && <h3>System RAM</h3>}
        <div className="two-col-fields">
          <Field label={memory.unified ? "Unified memory reserve" : "System RAM reserve"} help="Free RAM to leave when loading a model. Auto leaves 10%, with a 2 GiB minimum capped at a quarter of total memory.">
            <MemorySelect id="system-memory-reserve" disabledReason={disabledReason || ramFitBlockedReason} value={settings.memoryReserveMib ?? 0} choices={RAM_RESERVES} onChange={value => set("memoryReserveMib", value)} />
          </Field>
          <Field label={memory.unified ? "Provider memory load limit" : "Provider RAM load limit"} help="RAM budget for the provider and its models at load time. Auto allows 75% of the first 16 GiB of RAM and 85% of the rest, capped at total RAM minus the reserve.">
            <MemorySelect id="runner-memory-limit" disabledReason={disabledReason || ramFitBlockedReason} value={settings.runnerMemoryLimitMib ?? 0} choices={RAM_LIMITS} onChange={value => set("runnerMemoryLimitMib", value)} />
          </Field>
        </div>
      </section>
      </>}
      {memory.unified && <p className="form-help memory-protection-explanation">CPU and GPU share one memory pool. These limits cover both.</p>}
      <p className="form-help memory-protection-explanation">Budgets apply when models load. After a confirmed allocation failure during inference, hStudio releases idle models and lets other requests finish before unloading their models.</p>
      {(!system || system.memoryTopology === "unknown" || !system.memoryTopology) && <p className="form-help memory-protection-explanation">GPU memory type is unavailable. RAM load budgets still apply.</p>}
      </>}
    </div>
  </Panel>;
}
