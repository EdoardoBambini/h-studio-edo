import type { ReactNode } from "react";
import { Badge, Tooltip } from "./ui";
import "./discover.css";

export function memoryBytes(value: number | null) {
  return value === null ? "Unknown" : `${(value / 1024 ** 3).toFixed(2)} GiB`;
}

export function ModelDownloadFile({group, file, selected, disabled, unavailable, detail, titleDetails, children, onSelect}: {
  group: string;
  file: string;
  selected: boolean;
  disabled?: boolean;
  unavailable?: boolean;
  detail: ReactNode;
  titleDetails?: ReactNode;
  children?: ReactNode;
  onSelect: () => void;
}) {
  return <label className={`file-option discovery-file${selected ? " selected" : ""}${unavailable ? " unavailable" : ""}`}>
    <input type="radio" name={group} value={file} checked={selected} onChange={onSelect} disabled={disabled} />
    <div className="file-copy">
      <div className="model-title-line"><strong>{file}</strong>{titleDetails}</div>
      <p>{detail}</p>
      {children}
    </div>
  </label>;
}

export function DownloadFitBadge({label, tone, reason}: {
  label: string;
  tone: "success" | "warning" | "error" | "neutral";
  reason: string;
}) {
  return <Tooltip content={reason} focusable className="fit-explanation-trigger">
    <Badge tone={tone}>{label}</Badge>
  </Tooltip>;
}

export function ModelMemoryEstimate({title = "Memory estimate", description, controls, children}: {
  title?: string;
  description?: ReactNode;
  controls?: ReactNode;
  children: ReactNode;
}) {
  return <section className="surface-inset memory-estimate" aria-label={`Selected file ${title.toLowerCase()}`}>
    <div className="memory-estimate-heading">
      <div><h3>{title}</h3>{description && <p>{description}</p>}</div>
      {controls}
    </div>
    {children}
  </section>;
}

export function MemoryEstimateValues({rows, total}: {
  rows: {label: string; description?: string; value: ReactNode}[];
  total: ReactNode;
}) {
  return <dl className="memory-components">
    {rows.map(row => <div key={row.label}>
      <dt>{row.label}{row.description && <> <small>{row.description}</small></>}</dt>
      <dd>{row.value}</dd>
    </div>)}
    <div className="memory-total"><dt>Estimated working set</dt><dd>{total}</dd></div>
  </dl>;
}

export function MemoryEstimateCapacity({ramCapacityBytes, vramCapacityBytes, ramAvailableBytes, vramAvailableBytes, currentHeadroomInsufficient}: {
  ramCapacityBytes: number | null;
  vramCapacityBytes: number | null;
  ramAvailableBytes: number | null;
  vramAvailableBytes: number | null;
  currentHeadroomInsufficient?: boolean | null;
}) {
  if (ramCapacityBytes === null && vramCapacityBytes === null) return null;
  const pools = (ram: number | null, vram: number | null) =>
    [ramCapacityBytes !== null ? `${memoryBytes(ram)} RAM` : null,
      vramCapacityBytes !== null ? `${memoryBytes(vram)} VRAM` : null].filter(Boolean).join(" · ");
  return <div className="memory-capacity">
    <p>Capacity after safety reserve <strong>{pools(ramCapacityBytes, vramCapacityBytes)}</strong></p>
    <p>Available now {pools(ramAvailableBytes, vramAvailableBytes)}</p>
    {currentHeadroomInsufficient && <p className="memory-pressure">Available memory is below this estimate. Other models or applications may need to release memory.</p>}
  </div>;
}
