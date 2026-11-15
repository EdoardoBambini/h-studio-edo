import {
  Children,
  isValidElement,
  memo,
  useMemo,
  useEffect,
  useRef,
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
      const owned = artifactId(href);
      if (owned) return <ChatArtifact id={owned} fileName={typeof children === "string" ? children : "Attachment"} />;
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
        <div className="agent-code surface-inset">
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
      <div className="agent-markdown chat-markdown">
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
