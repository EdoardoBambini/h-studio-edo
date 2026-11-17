import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, isNative } from "./lib/bridge";
import { ChatArtifact } from "./ChatArtifact";
import { useChatReferences } from "./ChatReferences";
import { Icon } from "./icons";
import { Button } from "./ui";
import { ActionMenu } from "./ActionMenu";
import { showNativeActionMenu, type ActionMenuItem } from "./lib/actionMenu";
import { fileManagerLabel, isFileRevealClick } from "./lib/chatAttachments";

type Reference = Awaited<ReturnType<typeof api.agentOpenReference>>;
export function pathReferenceIcon(path: string) {
  return /\.[a-z\d]{1,12}(?::\d+(?::\d+)?)?$/i.test(path) ? "file" as const : "folder" as const;
}
function report(error: unknown) {
  window.dispatchEvent(new CustomEvent("hstudio-action-error", {detail: error instanceof Error ? error.message : String(error)}));
}

/** Only an explicit desktop action opens a host reference. Folders use the OS. */
export function ChatPathReference({path, children}: {path: string; children: ReactNode}) {
  const {sessionId, remote} = useChatReferences();
  const [reference, setReference] = useState<Extract<Reference, {kind: "file"}> | null>(null);
  const [reading, setReading] = useState(false);
  const [menu, setMenu] = useState<{x:number; y:number} | null>(null);
  const epoch = useRef(0);
  useEffect(() => {
    setReference(null); setReading(false); setMenu(null);
    return () => { epoch.current++; };
  }, [sessionId, path, remote]);
  async function reveal() {
    if (sessionId && !remote && isNative()) await api.agentRevealReference(sessionId, path);
  }
  async function open() {
    if (!sessionId || remote || !isNative()) return;
    const version = ++epoch.current;
    setReading(true);
    try {
      const result = await api.agentOpenReference(sessionId, path);
      if (version !== epoch.current) return;
      if (result.kind === "directory") await reveal();
      else setReference(result);
    } catch (reason) { if (version === epoch.current) report(reason); }
    finally { if (version === epoch.current) setReading(false); }
  }
  if (remote || !sessionId || !isNative()) return <>{children}</>;
  const revealLabel = fileManagerLabel();
  const actions: ActionMenuItem[] = [{id:"reveal-reference",label:revealLabel,icon:"folder",action:reveal}];
  return <>
    <button type="button" className="chat-inline-reference" disabled={reading} aria-busy={reading || undefined} onClick={event => {
      if (isFileRevealClick(event)) { event.preventDefault(); void reveal().catch(report); }
      else void open();
    }} onContextMenu={event => {
      event.preventDefault(); event.stopPropagation();
      const bounds=event.currentTarget.getBoundingClientRect();
      const position={x:event.clientX || bounds.left+8,y:event.clientY || bounds.bottom};
      void showNativeActionMenu(actions,position).then(shown=>{if(!shown)setMenu(position);}).catch(report);
    }} title={path}>
      <Icon name={pathReferenceIcon(path)}/><span>{children}</span>
    </button>
    {menu && <ActionMenu {...menu} items={actions} label="File actions" onClose={()=>setMenu(null)}/>}
    {reference && <ChatArtifact key={reference.artifact.id} {...reference.artifact} previewOnly onPreviewClose={()=>{epoch.current++;setReference(null);}}
      previewHeaderActions={<Button small icon="folder" ariaLabel={revealLabel} title={revealLabel} onClick={()=>void reveal().catch(report)}/>}/>}
  </>;
}
