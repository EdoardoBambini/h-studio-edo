import type { CSSProperties } from "react";
import mark from "../assets/mark-flat.svg";
import lightMark from "../assets/mark-flat-light.svg";

/** Flat artwork for desktop and shared-chat surfaces. */
export function BrandMark() {
  return <span className="brand-mark" aria-hidden="true" style={{"--brand-mark-dark":`url("${mark}")`, "--brand-mark-light":`url("${lightMark}")`} as CSSProperties}/>;
}
