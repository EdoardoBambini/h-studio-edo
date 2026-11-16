import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api, isNative } from "./lib/bridge";
import { ChatArtifact } from "./ChatArtifact";
import { useChatReferences } from "./ChatReferences";
import { Icon } from "./icons";
import { Spinner } from "./Spinner";
import { Button, Modal, bytes } from "./ui";
import type { ReactNode } from "react";

type Reference = Awaited<ReturnType<typeof api.agentOpenReference>>;
export function pathReferenceIcon(path: string) {
  return /\.[a-z\d]{1,12}(?::\d+(?::\d+)?)?$/i.test(path) ? "file" as const : "folder" as const;
}
function referenceError(error: unknown) { return error instanceof Error ? error.message : String(error); }

/** Reading a model-mentioned host path always starts with an explicit desktop click. */
export function ChatPathReference({path, children}: {path: string; children: ReactNode}) {
  const {sessionId, remote} = useChatReferences();
  const [reference, setReference] = useState<Reference | null>(null);
  const [opened, setOpened] = useState(false);
  const [reading, setReading] = useState(false);
  const [error, setError] = useState("");
  const [activePath, setActivePath] = useState(path);
  const [history, setHistory] = useState<string[]>([]);
  const epoch = useRef(0);
  useEffect(() => {
    setOpened(false); setReference(null); setHistory([]); setError(""); setReading(false);
    return () => { epoch.current++; };
  }, [sessionId, path]);
  const close = () => { epoch.current++; setOpened(false); setReference(null); setHistory([]); setError(""); };
  async function open(value: string, previous?: string) {
    if (!sessionId || remote || !isNative()) return;
    const version = ++epoch.current;
    setOpened(true); setReading(true); setError(""); setActivePath(value);
    try {
      const result = await api.agentOpenReference(sessionId, value);
      if (version !== epoch.current) return;
      setReference(result);
      if (previous) setHistory(items => [...items, previous]);
    } catch (reason) { if (version === epoch.current) setError(referenceError(reason)); }
    finally { if (version === epoch.current) setReading(false); }
  }
  if (remote || !sessionId || !isNative()) return <>{children}</>;
  const directory = reference?.kind === "directory" ? reference : undefined;
  const file = reference?.kind === "file" ? reference : undefined;
  const platform = typeof navigator === "undefined" ? "" : navigator.platform;
  const revealLabel = platform.startsWith("Mac") ? "Show in Finder" : platform.startsWith("Win") ? "Show in File Explorer" : "Show in file manager";
  const back = history.length > 0 && <Button small icon="arrowLeft" ariaLabel="Back to folder" disabled={reading} onClick={() => {
    const previous = history.at(-1)!; setHistory(items => items.slice(0, -1)); void open(previous);
  }}/>;
  const reveal = !reading && <Button small icon="folder" ariaLabel={revealLabel} title={revealLabel} onClick={() => {
    void api.agentRevealReference(sessionId, error ? activePath : reference?.path || activePath).catch(reason => setError(referenceError(reason)));
  }}/>;
  return <>
    <button type="button" className="chat-inline-reference" onClick={() => void open(path)} title={path}>
      <Icon name={pathReferenceIcon(path)}/><span>{children}</span>
    </button>
    {opened && !reading && !error && file ? <ChatArtifact key={file.artifact.id} {...file.artifact} previewOnly onPreviewClose={close} previewHeaderActions={<>{back}{reveal}</>}/>
      : opened && createPortal(<Modal className="chat-path-dialog" title={reading || error ? activePath : directory?.path || path}
        onClose={close} headerActions={<>
          {back}
          {reveal}
        </>}>
        {reading ? <div className="chat-path-loading"><Spinner label="Opening path"/></div>
          : error ? <p className="form-help" role="alert">{error}</p>
          : directory && <div className="chat-path-list">
            {directory.entries.length === 0 && <p className="form-help">This folder is empty</p>}
            {directory.entries.map(entry => <button type="button" key={entry.path} className="chat-path-entry" onClick={() => void open(entry.path, directory.path)}>
              <Icon name={entry.isDirectory ? "folder" : "file"}/><span>{entry.name}</span>
              {!entry.isDirectory && entry.sizeBytes != null && <small>{bytes(entry.sizeBytes)}</small>}
            </button>)}
            {directory.truncated && <p className="form-help">Only the first 300 items are shown</p>}
          </div>}
      </Modal>, document.body)}
  </>;
}
