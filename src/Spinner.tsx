import "./spinner.css";

const MATRIX_ORDER = [[0, 0], [1, 0], [0, 1], [2, 0], [1, 1], [0, 2], [2, 1], [1, 2], [2, 2]] as const;

/** A stationary block matrix; brightness sweeps diagonally across the grid. */
export function Spinner({ className = "", label }: { className?: string; label?: string }) {
  return <span className={`spinner ${className}`.trim()} role={label ? "status" : undefined}
    aria-label={label} aria-hidden={label ? undefined : true}>
    <svg viewBox="0 0 16 16" fill="none" shapeRendering="crispEdges" aria-hidden="true"
      style={{ width: "100%", height: "100%", display: "block" }}>
      {MATRIX_ORDER.map(([column, row], index) => <rect key={index}
        x={column * 6} y={row * 6} width="4" height="4" fill="currentColor"
        style={{ animationDelay: `${(index / MATRIX_ORDER.length - 1) * 1.2}s` }} />)}
    </svg>
  </span>;
}
