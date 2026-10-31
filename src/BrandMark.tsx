import mark from "../assets/mark.svg";

/** The same artwork is used by the desktop icons and the in-app watermark. */
export function BrandMark() {
  return <span className="brand-mark" aria-hidden="true" style={{backgroundImage:`url("${mark}")`}}/>;
}
