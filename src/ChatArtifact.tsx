import { useEffect, useRef, useState } from "react";
import { api, isNative } from "./lib/bridge";
import { Icon } from "./icons";
import { Spinner } from "./Spinner";
import { bytes } from "./ui";

const imageTypes = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);

export function artifactId(value?: string) {
  return value?.match(
    /^hstudio-artifact:([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i,
  )?.[1];
}

/** App-owned photos preview inline. Other artifacts are downloaded on demand. */
export function ChatArtifact({ id, alt, fileName, sizeBytes, mimeType }: {
  id: string;
  alt?: string;
  fileName?: string;
  sizeBytes?: number;
  mimeType?: string;
}) {
  const host = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);
  const [source, setSource] = useState<{id: string; url: string} | null>(null);
  const [previewError, setPreviewError] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [saving, setSaving] = useState(false);
  const native = isNative();
  const preview = mimeType ? imageTypes.has(mimeType) : !fileName;
  const url = `/chat/artifacts/${encodeURIComponent(id)}`;
  const imageSource = native ? (source?.id === id ? source.url : undefined) : url;
  const label = fileName || alt || "Image";

  useEffect(() => {
    if (!native || !preview || visible || !host.current) return;
    if (typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        setVisible(true);
        observer.disconnect();
      }
    }, {rootMargin: "160px"});
    observer.observe(host.current);
    return () => observer.disconnect();
  }, [native, preview, visible]);

  useEffect(() => {
    if (!native || !preview || !visible) return;
    let current = true;
    void api.agentReadArtifact(id).then((value) => {
      if (!current) return;
      if (imageTypes.has(value.mimeType)) {
        setSource({id, url: `data:${value.mimeType};base64,${value.dataBase64}`});
      } else {
        setPreviewError(true);
      }
    }).catch(() => {
      if (current) setPreviewError(true);
    });
    return () => { current = false; };
  }, [id, native, preview, visible]);

  async function save() {
    setSaving(true);
    setSaveError(false);
    try {
      await api.agentSaveArtifact(id);
    } catch {
      setSaveError(true);
    } finally {
      setSaving(false);
    }
  }

  return (
    <span ref={host} className="chat-attachment">
      {preview && (previewError
        ? <span className="form-help">Image preview unavailable.</span>
        : imageSource
          ? <img className="chat-artifact" src={imageSource} alt={alt || label} loading="lazy" onError={() => setPreviewError(true)} />
          : <span className="chat-artifact-loading"><Spinner />Loading image…</span>)}
      <span className="chat-attachment-file">
        <Icon name={preview ? "image" : "file"} />
        <span className="chat-attachment-name" title={label}>{label}</span>
        {sizeBytes !== undefined && <span className="chat-attachment-size">{bytes(sizeBytes)}</span>}
        {native
          ? <button className="chat-attachment-download" type="button" aria-label={`Save ${label}`}
              title="Save attachment" disabled={saving} onClick={() => void save()}>
              {saving ? <Spinner /> : <Icon name="download" />}
            </button>
          : <a className="chat-attachment-download" aria-label={`Download ${label}`}
              title="Download attachment" href={`${url}?download=true`} download={fileName}>
              <Icon name="download" />
            </a>}
      </span>
      {saveError && <span className="form-help" role="alert">Could not save the attachment.</span>}
    </span>
  );
}
