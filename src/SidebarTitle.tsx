import { useLayoutEffect, useRef, useState } from "react";
import { Tooltip } from "./Tooltip";

/** Reveal a full label only when the visible title is actually ellipsized. */
export function SidebarTitle({ title }: {title: string}) {
  const text = useRef<HTMLSpanElement>(null);
  const [overflow, setOverflow] = useState(false);
  useLayoutEffect(() => {
    const element = text.current;
    if (!element) return;
    let disposed = false;
    const measure = () => { if (!disposed) setOverflow(element.scrollWidth > element.clientWidth + 1); };
    measure();
    const observer = new ResizeObserver(measure); observer.observe(element);
    void document.fonts.ready.then(measure); document.fonts.addEventListener("loadingdone", measure);
    return () => { disposed = true; observer.disconnect(); document.fonts.removeEventListener("loadingdone", measure); };
  }, [title]);
  return <Tooltip content={overflow ? title : ""} className="sidebar-title-hint" keepMounted hoverOnly><span className="sidebar-title" ref={text}>{title}</span></Tooltip>;
}
