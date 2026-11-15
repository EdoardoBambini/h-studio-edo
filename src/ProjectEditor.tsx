import { useState } from "react";
import { api } from "./lib/bridge";
import type { AgentProject } from "./lib/agent";
import { Button, Field, Modal, Notice, Setting, Switch } from "./ui";

export function ProjectEditor({ project, onClose, onSave }: {
  project: AgentProject | null;
  onClose: () => void;
  onSave: (project: AgentProject) => void;
}) {
  const [name, setName] = useState(project?.name || "");
  const [directories, setDirectories] = useState(project?.directories || []);
  const [sharedContext, setSharedContext] = useState(project?.sharedContext ?? false);
  const [busy, setBusy] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [error, setError] = useState("");
  const save = async () => {
    if (busy || choosing || !name.trim()) return;
    setBusy(true); setError("");
    try { onSave(await api.agentSaveProject({ id: project?.id, name: name.trim(), directories, sharedContext })); }
    catch (error) { setError(error instanceof Error ? error.message : String(error)); }
    finally { setBusy(false); }
  };
  return <Modal title={project ? "Edit project" : "Create project"} className="agent-project-editor"
    onClose={() => { if (!busy && !choosing) onClose(); }}
    footer={<><Button disabled={busy || choosing} onClick={onClose}>Cancel</Button><Button variant="primary" busy={busy} disabled={choosing || !name.trim()} onClick={() => void save()}>{project ? "Save changes" : "Create project"}</Button></>}>
    {error && <Notice tone="error">{error}</Notice>}
    <Field label="Project name"><input className="text-input" aria-label="Project name" autoFocus maxLength={160} value={name} disabled={busy} onChange={event => setName(event.target.value)} /></Field>
    <Field label="Folders" help="Files in these folders are part of this project.">
      <div className="agent-project-folders">{directories.map((directory, index) => <div className="surface-inset agent-project-folder" key={directory}>
        <span>{directory}</span><Button small icon="close" ariaLabel={`Remove folder ${directory}`} disabled={busy || choosing} onClick={() => setDirectories(items => items.filter((_, item) => item !== index))}/>
      </div>)}</div>
      <Button small icon="folder" disabled={busy || choosing || directories.length >= 16} disabledReason={directories.length >= 16 ? "A project can contain up to 16 folders." : undefined} onClick={() => {
        setChoosing(true); setError("");
        void api.chooseAgentDirectory().then(directory => { if (directory) setDirectories(items => items.includes(directory) ? items : [...items, directory]); })
          .catch(error => setError(error instanceof Error ? error.message : String(error))).finally(() => setChoosing(false));
      }}>{choosing ? "Select folder…" : "Add folder"}</Button>
    </Field>
    <Setting title="Share context between chats" description="Let chats use this project’s other conversations. Requires Read files in Settings → Tools.">
      <Switch label="Share context between chats" checked={sharedContext} disabled={busy} onChange={() => setSharedContext(value => !value)}/>
    </Setting>
  </Modal>;
}
