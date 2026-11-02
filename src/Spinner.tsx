import "./spinner.css";

/** A fixed, centered silhouette; only the light passes between the segments. */
export function Spinner({ className = "", label }: { className?: string; label?: string }) {
  return <span className={`spinner ${className}`.trim()} role={label ? "status" : undefined}
    aria-label={label} aria-hidden={label ? undefined : true}>
    <svg viewBox="0 0 24 24" fill="none" aria-hidden="true"
      style={{ width: "100%", height: "100%", display: "block" }}>
      {Array.from({ length: 8 }, (_, index) => <line key={index}
        x1="12" y1="3.5" x2="12" y2="7" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round"
        transform={`rotate(${index * 45} 12 12)`} style={{ animationDelay: `${index * 125 - 1000}ms` }} />)}
    </svg>
  </span>;
}
