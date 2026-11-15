import type { CSSProperties } from "react";
import mark from "../assets/mark.svg";
import lightMark from "../assets/mark-light.svg";

/** The same artwork is used by the desktop icons and the in-app watermark. */
export function BrandMark() {
  return <span className="brand-mark" aria-hidden="true" style={{"--brand-mark-dark":`url("${mark}")`, "--brand-mark-light":`url("${lightMark}")`} as CSSProperties}/>;
}
