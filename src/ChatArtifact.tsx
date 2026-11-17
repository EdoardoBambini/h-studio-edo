import { lazy, Suspense, useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { api, isNative } from "./lib/bridge";
import { artifactDataFile, attachmentPath, attachmentPreviewKind, attachmentType, fileManagerLabel, isFileRevealClick } from "./lib/chatAttachments";
import { showNativeActionMenu, type ActionMenuItem } from "./lib/actionMenu";
import { ActionMenu } from "./ActionMenu";
import { Icon } from "./icons";
import { Spinner } from "./Spinner";
import { Button, Modal, bytes } from "./ui";
import "./chat-attachments.css";

const PdfAttachmentPreview = lazy(() => import("./PdfAttachmentPreview"));

export function artifactId(value?: string) {
  return value?.match(/^hstudio-artifact:([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i)?.[1];
}
function report(error: unknown) {
  window.dispatchEvent(new CustomEvent("hstudio-action-error", {detail: error instanceof Error ? error.message : String(error)}));
}

/** One attachment presentation for drafts, received files and generated files. */
export function ChatArtifact({ id, alt, fileName, sizeBytes, mimeType, file, onRemove, disabled = false, previewOnly = false, onPreviewClose, previewHeaderActions }: {
  id?: string; alt?: string; fileName?: string; sizeBytes?: number; mimeType?: string;
  file?: File; onRemove?: () => void; disabled?: boolean;
  previewOnly?: boolean; onPreviewClose?: () => void;
  previewHeaderActions?: ReactNode;
}) {
  const host = useRef<HTMLSpanElement>(null);
  const [loaded, setLoaded] = useState<{id: string; file: File} | null>(null);
  const sourceFile = file || (loaded && loaded.id === id ? loaded.file : undefined);
  const label = sourceFile?.name || fileName || alt || "Attachment";
  const mime = mimeType || sourceFile?.type || "";
  const kind = attachmentPreviewKind(mime, label);
  const [objectUrl, setObjectUrl] = useState<{file: File; url: string}>();
  const url = objectUrl?.file === sourceFile ? objectUrl?.url : undefined;
  const [preview, setPreview] = useState(false);
  const [reading, setReading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [text, setText] = useState("");
  const [imageFailed, setImageFailed] = useState(false);
  const [menu, setMenu] = useState<{x: number; y: number} | null>(null);
  const request = useRef<Promise<File> | null>(null);
  const currentId = useRef(id);
  currentId.current = id;
  const native = isNative();
  const draft = !!file;
  const size = sizeBytes ?? sourceFile?.size;
  async function read() {
    if (sourceFile) return sourceFile;
    if (!id) throw new Error("This attachment is unavailable.");
    if (!request.current) request.current = (native ? api.agentReadArtifact(id) : fetch(`/chat/artifacts/${encodeURIComponent(id)}`, {credentials: "same-origin"}).then(async response => {
      if (!response.ok) throw new Error("This attachment is unavailable.");
      const blob = await response.blob();
      let name = label;
      try { name = decodeURIComponent(response.headers.get("x-hstudio-file-name") || "") || label; } catch { /* Invalid metadata falls back to the message label. */ }
      const type = response.headers.get("x-hstudio-file-type");
      return new File([blob], name, {type: type && /^(image\/(png|jpeg|webp|gif)|application\/(pdf|octet-stream)|text\/plain)$/.test(type) ? type : blob.type});
    })).then(value => value instanceof File ? value : artifactDataFile(value)).then(value => {
      if (currentId.current === id) setLoaded({id, file: value}); return value;
    }).catch(reason => { if (currentId.current === id) request.current = null; throw reason; });
    return request.current;
  }
  useEffect(() => { request.current = null; setError(""); setLoaded(null); setImageFailed(false); }, [id, file]);
  useEffect(() => {
    if (!sourceFile) return;
    const value = URL.createObjectURL(sourceFile); setObjectUrl({file: sourceFile, url: value});
    return () => { URL.revokeObjectURL(value); };
  }, [sourceFile]);
  useEffect(() => {
    if (!host.current || file || !id || mimeType && kind !== "image") return;
    let current = true;
    const load = () => { void read().catch(() => { if (current) setError("Preview unavailable"); }); };
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) { observer.disconnect(); load(); }
    }, {rootMargin: "80px"});
    observer.observe(host.current);
    return () => { current = false; observer.disconnect(); };
    // Only cards near the viewport load bytes, preserving transcript virtualization.
  }, [id, file, mimeType, kind]);
  useEffect(() => {
    if (!preview || !sourceFile || kind !== "text") return;
    let current = true;
    void sourceFile.slice(0, 200_000).text().then(value => { if (current) setText(value); });
    return () => { current = false; };
  }, [preview, sourceFile, kind]);
  async function open() {
    setPreview(true); setReading(true); setError("");
    try { await read(); } catch (reason) { setError(reason instanceof Error ? reason.message : String(reason)); }
    finally { setReading(false); }
  }
  useEffect(() => { if (previewOnly) void open(); }, [previewOnly, id]);
  async function save() {
    if (!id) return;
    setSaving(true);
    try {
      if (native) await api.agentSaveArtifact(id);
      else {
        const link = document.createElement("a"); link.href = `/chat/artifacts/${encodeURIComponent(id)}?download=true`;
        link.download = label; document.body.appendChild(link); link.click(); link.remove();
      }
    } catch (reason) { report(reason); } finally { setSaving(false); }
  }
  const revealLabel = fileManagerLabel();
  const original = file && attachmentPath(file);
  async function reveal() {
    if (!native) return;
    if (draft) {
      if (!original) throw new Error("Use the desktop file picker to reveal this file’s location");
      await api.chatRevealAttachment(original);
    } else if (id) await api.agentRevealArtifact(id);
  }
  const actions: ActionMenuItem[] = [
    draft ? {id: "remove-attachment", label: "Remove attachment", icon: "close", disabled, action: onRemove}
      : {id: "download-attachment", label: "Download", icon: "download", action: save},
    {id: "reveal-attachment", label: revealLabel, icon: "folder", separatorBefore: true,
      disabled: !native || draft && !original,
      reason: !native ? "Available in the desktop app" : draft && !original ? "Use the desktop file picker to reveal this file’s location" : undefined,
      action: reveal},
  ];
  return <span ref={host} className={previewOnly ? "chat-reference-preview-host" : "chat-attachment"}>
    {!previewOnly && <span className="chat-attachment-card surface-inset" onContextMenu={event => {
      event.preventDefault(); event.stopPropagation();
      const bounds = event.currentTarget.getBoundingClientRect();
      const position = {x: event.clientX || bounds.left + 8, y: event.clientY || bounds.bottom};
      void showNativeActionMenu(actions, position).then(shown => { if (!shown) setMenu(position); }).catch(report);
    }}>
      <button type="button" className="chat-attachment-open" aria-label={`Preview ${label}`} onClick={event => {
        if (native && isFileRevealClick(event)) { event.preventDefault(); void reveal().catch(report); }
        else void open();
      }}>
        <span className="chat-attachment-thumbnail">{kind === "image" && url && !imageFailed ? <img src={url} alt="" onError={() => setImageFailed(true)} /> : <Icon name="attachment"/>}</span>
        <span className="chat-attachment-label"><strong title={label}>{label}</strong><span>{attachmentType(label, mime)}{size !== undefined && <> · {bytes(size)}</>}</span></span>
      </button>
      <button type="button" className="chat-attachment-action icon-control" disabled={draft ? disabled : saving}
        aria-label={`${draft ? "Remove" : "Download"} ${label}`} onClick={draft ? onRemove : () => void save()}>
        {saving ? <Spinner/> : <Icon name={draft ? "close" : "download"}/>}</button>
    </span>}
    {menu && <ActionMenu {...menu} items={actions} label="Attachment actions" onClose={() => setMenu(null)}/>}
    {preview && createPortal(<Modal className="attachment-preview-modal" title={label} onClose={() => { setPreview(false); onPreviewClose?.(); }}
      headerActions={<>{previewHeaderActions}{!draft && <Button small icon="download" ariaLabel={`Download ${label}`} disabled={saving} onClick={() => void save()}/>}</>}>
      <div className={`attachment-preview-content is-${kind}`}>
        {reading ? <Spinner label="Opening preview"/> : error ? <div className="attachment-preview-fallback"><Icon name="attachment"/><p>{error}</p></div>
          : kind === "image" && url && !imageFailed ? <img src={url} alt={alt || label} onError={() => setImageFailed(true)}/>
          : kind === "pdf" && sourceFile ? <Suspense fallback={<Spinner label="Loading PDF preview"/>}><PdfAttachmentPreview file={sourceFile}/></Suspense>
          : kind === "text" ? <pre>{text}{sourceFile && sourceFile.size > 200_000 ? "\n\nPreview limited to the first 200 KB" : ""}</pre>
          : <div className="attachment-preview-fallback"><Icon name="attachment"/><strong>{attachmentType(label, mime)} file</strong><span>{size !== undefined ? bytes(size) : ""}</span><p>Preview is not available for this file type</p></div>}
      </div>
    </Modal>, document.body)}
  </span>;
}
