import type {RefObject} from "react";
import {createPortal} from "react-dom";
import "./chat-drag-preview.css";

/** A noninteractive drag image: project hit testing still sees the rows below. */
export function ChatDragPreview({preview, previewRef}: {
  preview: {title: string; width: number} | null;
  previewRef: RefObject<HTMLDivElement | null>;
}) {
  return preview && createPortal(<div ref={previewRef} className="chat-drag-preview" aria-hidden="true"
    style={{width: preview.width}}><span>{preview.title}</span></div>, document.body);
}
