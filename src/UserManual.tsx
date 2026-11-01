import { Children, isValidElement, useMemo, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import manual from "../docs/USER_MANUAL.md?raw";
import { manualHeadingId, manualLink } from "./lib/manual";
import "./chat-markdown.css";
import "./user-manual.css";

function plainText(children: ReactNode): string {
  return Children.toArray(children).map(child => isValidElement<{children?: ReactNode}>(child)
    ? plainText(child.props.children) : String(child ?? "")).join("");
}

/** The primary guide ships with the app and remains readable offline. */
export function UserManual() {
  const components = useMemo<Components>(() => ({
    h1: ({ children }) => <h1 id={`manual-${manualHeadingId(plainText(children))}`}>{children}</h1>,
    h2: ({ children }) => <h2 id={`manual-${manualHeadingId(plainText(children))}`}>{children}</h2>,
    h3: ({ children }) => <h3 id={`manual-${manualHeadingId(plainText(children))}`}>{children}</h3>,
    a: ({ children, href }) => {
      if (!href) return <span>{children}</span>;
      const section = href.startsWith("#manual-");
      return <a href={href} target={section ? undefined : "_blank"} rel={section ? undefined : "noopener noreferrer"}
        onClick={section ? event => {
          event.preventDefault();
          const heading = document.getElementById(decodeURIComponent(href.slice(1)));
          if (!heading) return;
          heading.scrollIntoView({ block: "start", behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth" });
          heading.tabIndex = -1;
          heading.focus({ preventScroll: true });
        } : undefined}>{children}</a>;
    },
    table: ({ children }) => <div className="chat-markdown-table"><table>{children}</table></div>,
  }), []);
  return <article className="user-manual chat-markdown" aria-label="User manual">
    <ReactMarkdown remarkPlugins={[remarkGfm]} components={components} urlTransform={manualLink}>{manual}</ReactMarkdown>
  </article>;
}
