import { useEffect, useId, useRef, useState } from "react";
import { Icon } from "./icons";
import "./sidebar-search.css";

/** The same compact title and optional search field in every indexed sidebar. */
export function SidebarSearchHeader({title, placeholder, query, onQueryChange}: {
  title: string;
  placeholder: string;
  query: string;
  onQueryChange: (query: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const id = useId();
  const label = placeholder.replace(/\.{3}$/, "");
  useEffect(() => { if (open) input.current?.focus({preventScroll: true}); }, [open]);
  const close = () => { setOpen(false); onQueryChange(""); toggle.current?.focus({preventScroll: true}); };
  return <>
    <div className="sidebar-search-header">
      <h2>{title}</h2>
      <button ref={toggle} type="button" className={`sidebar-search-toggle icon-control${open ? " is-active" : ""}`}
        aria-label={label} aria-expanded={open} aria-controls={id}
        onClick={() => open ? close() : setOpen(true)}><Icon name="search"/></button>
    </div>
    {open && <div className="sidebar-search-field" id={id}>
      <Icon name="search"/>
      <input ref={input} type="search" aria-label={label} placeholder={placeholder} value={query}
        autoCapitalize="none" autoCorrect="off" spellCheck={false}
        onChange={event => onQueryChange(event.target.value)}
        onKeyDown={event => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); close(); } }}/>
    </div>}
  </>;
}
