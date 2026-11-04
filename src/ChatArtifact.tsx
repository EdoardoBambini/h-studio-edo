import { useEffect, useState } from "react";
import { api, isNative } from "./lib/bridge";
import { Spinner } from "./Spinner";

export function artifactId(value?: string) {
  return value?.match(
    /^hstudio-artifact:([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i,
  )?.[1];
}
/** Only app-owned generated artifacts load automatically; remote image URLs stay links. */
export function ChatArtifact({ id, alt }: { id: string; alt?: string }) {
  const [source, setSource] = useState<string | null>(null),
    [error, setError] = useState(false);
  useEffect(() => {
    let current = true;
    setSource(null);
    setError(false);
    if (!isNative()) {
      setSource(`/chat/artifacts/${encodeURIComponent(id)}`);
      return;
    }
    void api
      .agentReadArtifact(id)
      .then((value) => {
        if (
          current &&
          ["image/png", "image/jpeg", "image/webp"].includes(value.mimeType)
        )
          setSource(`data:${value.mimeType};base64,${value.dataBase64}`);
      })
      .catch(() => {
        if (current) setError(true);
      });
    return () => {
      current = false;
    };
  }, [id]);
  if (error)
    return <span className="form-help">Generated image unavailable.</span>;
  if (!source)
    return (
      <span className="chat-artifact-loading">
        <Spinner />
        Loading image…
      </span>
    );
  return (
    <img
      className="chat-artifact"
      src={source}
      alt={alt || "Generated image"}
      loading="lazy"
      onError={() => setError(true)}
    />
  );
}
