import {
  Children,
  isValidElement,
  memo,
  useMemo,
  useEffect,
  useRef,
  type MouseEvent,
  type ReactNode,
} from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import rehypeHighlight from "rehype-highlight";
import { safeExternalUrl } from "./lib/agent";
import { ChatArtifact, artifactId } from "./ChatArtifact";
import { Button } from "./ui";
import { StreamingContext, StreamingSpan, rehypeStreamingText } from "./StreamingText";
import "./chat-markdown.css";

function nodeText(node: ReactNode): string {
  return Children.toArray(node)
    .map((child) =>
      typeof child === "string" || typeof child === "number"
        ? String(child)
        : isValidElement<{ children?: ReactNode }>(child)
        ? nodeText(child.props.children)
        : ""
    )
    .join("");
}

/** CommonMark/GFM rendered as React nodes; model HTML never becomes DOM. */
export const ChatMarkdown = memo(function ChatMarkdown({
  text,
  onCopy,
  streaming = false,
  animateInitial = false,
}: {
  text: string;
  onCopy: (text: string) => void;
  streaming?: boolean;
  animateInitial?: boolean;
}) {
  const mounted = useRef(false);
  const hasStreamed = useRef(streaming);
  if (streaming) hasStreamed.current = true;
  useEffect(() => { mounted.current = true; }, []);
  const components = useMemo<Components>(() => ({
    span: StreamingSpan,
    a: ({ children, href }) => {
      const safe = href && safeExternalUrl(href);
      return safe ? (
        <a href={safe} target="_blank" rel="noopener noreferrer">
          {children}
        </a>
      ) : (
        <span>{children}</span>
      );
    },
    // Loading an image is a network request. Keep model-supplied images
    // as explicit links, rather than making requests during rendering.
    img: ({ alt, src }) => {
      const owned=typeof src==="string" && artifactId(src);
      if(owned)return <ChatArtifact id={owned} alt={alt}/>;
      const safe = typeof src === "string" && safeExternalUrl(src);
      const label = alt ? `Image: ${alt}` : "Image";
      return safe ? (
        <a href={safe} target="_blank" rel="noopener noreferrer">
          {label}
        </a>
      ) : (
        <span>{label}</span>
      );
    },
    pre: ({ children }) => {
      const child = Children.toArray(children)[0];
      const className = isValidElement<{ className?: string }>(child)
        ? child.props.className
        : undefined;
      const language = className?.match(/language-([a-z\d_+#.-]+)/i)?.[1];
      const code = nodeText(children);
      return (
        <div className="agent-code">
          <div>
            <span>{language || "Code"}</span>
            <Button
              small
              icon="copy"
              ariaLabel="Copy code"
              title="Copy code"
              onClick={() => onCopy(code)}
            />
          </div>
          <pre>{children}</pre>
        </div>
      );
    },
    table: ({ children, ...props }) => {
      // Do not pass the parser's `node` object to a DOM element.
      const { node: _node, ...attributes } = props;
      return (
        <div className="chat-markdown-table">
          <table {...attributes}>{children}</table>
        </div>
      );
    },
  }), [onCopy]);
  return (
    <StreamingContext.Provider value={{live: streaming, animateNewNodes: mounted.current || animateInitial}}>
      <div className="agent-markdown chat-markdown" onMouseDown={containMessageSelection}>
        <ReactMarkdown
          remarkPlugins={[remarkGfm]}
          rehypePlugins={hasStreamed.current
            ? [[rehypeHighlight, { detect: false }], rehypeStreamingText]
            : [[rehypeHighlight, { detect: false }]]}
          urlTransform={(value) => artifactId(value) ? value : safeExternalUrl(value) || ""}
          components={components}
        >
          {text}
        </ReactMarkdown>
      </div>
    </StreamingContext.Provider>
  );
});

/** Keep native triple-click paragraph selection inside the clicked message. */
export function containMessageSelection(event: MouseEvent<HTMLElement>) {
  if (event.button !== 0 || event.detail !== 3) return;
  const target = event.target instanceof Element ? event.target : null;
  if (
    !target ||
    target.closest(
      "a, button, input, textarea, select, [role=button], [contenteditable=true]"
    )
  )
    return;
  const block = target.closest(
    "p, li, pre, blockquote, h1, h2, h3, h4, h5, h6, td, th"
  );
  const markdown = block?.closest(".chat-markdown");
  if (!block || !markdown || !event.currentTarget.contains(markdown)) return;
  const selection = block.ownerDocument.getSelection();
  if (!selection) return;
  event.preventDefault();
  const range = block.ownerDocument.createRange();
  range.selectNodeContents(block);
  selection.removeAllRanges();
  selection.addRange(range);
}
