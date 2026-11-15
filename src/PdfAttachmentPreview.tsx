import {useEffect, useRef, useState} from "react";
import {getDocument, GlobalWorkerOptions, type PDFDocumentProxy} from "pdfjs-dist/legacy/build/pdf.mjs";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
import {Button} from "./ui";
import {Spinner} from "./Spinner";
import {Icon} from "./icons";
GlobalWorkerOptions.workerSrc = workerUrl;

/** Render document pages as pixels, without scripts, actions, links or HTML. */
export default function PdfAttachmentPreview({file}: {file: File}) {
  const [document, setDocument] = useState<PDFDocumentProxy | null>(null);
  const [page, setPage] = useState(1);
  const [error, setError] = useState("");
  const [rendering, setRendering] = useState(true);
  const canvas = useRef<HTMLCanvasElement>(null);
  const host = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(640);
  useEffect(() => {
    if (!host.current) return;
    const observer = new ResizeObserver(([entry]) => setWidth(Math.max(100, entry.contentRect.width - 24)));
    observer.observe(host.current); return () => observer.disconnect();
  }, []);
  useEffect(() => {
    let disposed = false;
    let task: ReturnType<typeof getDocument> | undefined;
    setError(""); setDocument(null); setPage(1);
    void file.arrayBuffer().then(data => {
      if (disposed) return;
      task = getDocument({data, enableXfa: false, useWasm: false, useSystemFonts: true,
        disableAutoFetch: true, disableStream: true, maxImageSize: 16_000_000, canvasMaxAreaInBytes: 16_000_000});
      return task.promise;
    }).then(value => { if (value && !disposed) setDocument(value); }).catch(() => { if (!disposed) setError("This PDF could not be previewed. Download the file to open it in another app."); });
    return () => { disposed = true; if (task) void task.destroy(); };
  }, [file]);
  useEffect(() => {
    if (!document || !canvas.current) return;
    let disposed = false;
    let task: ReturnType<Awaited<ReturnType<PDFDocumentProxy["getPage"]>>["render"]> | undefined;
    const element = canvas.current;
    setRendering(true);
    void document.getPage(page).then(value => {
      if (disposed) return;
      const base = value.getViewport({scale: 1});
      const displayScale = Math.min(width / base.width, 2);
      const desiredScale = displayScale * Math.min(window.devicePixelRatio || 1, 2);
      const scale = Math.min(desiredScale, Math.sqrt(4_000_000 / (base.width * base.height)));
      const viewport = value.getViewport({scale});
      element.width = Math.ceil(viewport.width); element.height = Math.ceil(viewport.height);
      element.style.width = `${base.width * displayScale}px`; element.style.height = `${base.height * displayScale}px`;
      task = value.render({canvas: element, viewport});
      return task.promise;
    }).then(() => { if (!disposed) setRendering(false); }).catch(reason => {
      if (!disposed && reason?.name !== "RenderingCancelledException") { setRendering(false); setError("This PDF page could not be previewed."); }
    });
    return () => { disposed = true; task?.cancel(); };
  }, [document, page, width]);
  return <div className="attachment-pdf" ref={host}>
    {error ? <div className="attachment-preview-fallback"><Icon name="file"/><p>{error}</p></div> : <>
      <div className="attachment-pdf-page">{rendering && <Spinner label="Loading PDF preview"/>}<canvas ref={canvas} aria-label={`PDF page ${page}`} style={{visibility: rendering ? "hidden" : "visible"}}/></div>
      {document && document.numPages > 1 && <div className="attachment-pdf-controls"><Button small icon="arrowLeft" ariaLabel="Previous PDF page" disabled={page === 1} onClick={() => setPage(value => value - 1)}/><span>{page} / {document.numPages}</span><Button small icon="arrowRight" ariaLabel="Next PDF page" disabled={page === document.numPages} onClick={() => setPage(value => value + 1)}/></div>}
    </>}
  </div>;
}
