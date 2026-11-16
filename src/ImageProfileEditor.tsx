import { useState } from "react";
import { reportFieldError } from "./FieldErrors";
import type { ImageProfile } from "./lib/imageProfiles";
import type { ImageCatalogEntry } from "./lib/types";
import { Button, Field, Modal, Notice, Setting, Switch } from "./ui";
import { Tabs } from "./Tabs";
import { imageModelCapabilities, ModelCapabilityList } from "./ModelCapabilities";
import { ImageModelInfo } from "./ModelInfo";

export function ImageProfileEditor({profile, model, profiles, runtimeReady, creating = false, busy, blockedReason, saveBlockedReason, deleteBlockedReason, aliasTaken, onSave, onDelete, onDeleteModel, deleteModelReason, onClose}: {
  profile: ImageProfile;
  model?: ImageCatalogEntry;
  profiles?: readonly ImageProfile[];
  runtimeReady?: boolean;
  creating?: boolean;
  busy: boolean;
  blockedReason?: string;
  saveBlockedReason?: (profile: ImageProfile) => string | undefined;
  deleteBlockedReason?: string;
  aliasTaken: (alias: string) => boolean;
  onSave: (profile: ImageProfile) => void;
  onDelete?: () => void;
  onDeleteModel?: () => void;
  deleteModelReason?: string;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState(profile);
  const [tab, setTab] = useState("general");
  const isDefault = profile.isDefault === true;
  const unavailable = model?.repairNeeded || !model;
  const save = () => {
    const apiAlias = draft.apiAlias.trim();
    if (!/^[a-zA-Z0-9_.-]{1,160}$/.test(apiAlias)) {
      setTab("general");
      reportFieldError("image-profile-alias", "Use up to 160 letters, numbers, hyphens, underscores or periods.");
      return;
    }
    if (aliasTaken(apiAlias)) {
      setTab("general");
      reportFieldError("image-profile-alias", "This Model ID is already in use.");
      return;
    }
    const name = draft.name.trim() || apiAlias;
    if (new TextEncoder().encode(name).length > 320) {
      setTab("general");
      reportFieldError("image-profile-name", "The display name is too long.");
      return;
    }
    onSave({...draft, apiAlias, name});
  };
  const saveBlocked = blockedReason || saveBlockedReason?.(draft) || (unavailable && draft.enabled ? "The image model is unavailable." : undefined);
  return <Modal title={`${profile.name.trim() || model?.name || profile.apiAlias}'s settings`} onClose={onClose}
    headerDetails={<ModelCapabilityList capabilities={imageModelCapabilities(model?.supportsEdit)} labels />}
    footer={<>
      <div style={{marginRight:"auto"}}>
        {isDefault && onDeleteModel && <Button variant="danger" icon="trash"
          disabled={busy || !!deleteModelReason} disabledReason={deleteModelReason || (busy ? "Settings are being saved." : undefined)}
          onClick={onDeleteModel}>Delete model</Button>}
        {onDelete && !isDefault && <Button variant="danger" icon="close" disabled={busy || !!blockedReason || !!deleteBlockedReason}
          disabledReason={blockedReason || deleteBlockedReason} onClick={onDelete}>Delete variant</Button>}
      </div>
      <Button onClick={onClose}>Cancel</Button>
      <Button variant="primary" busy={busy} disabled={!!saveBlocked} disabledReason={saveBlocked}
        validate onClick={save}>{creating && !isDefault ? "Create variant" : "Save changes"}</Button>
    </>}>
    <Tabs role="group" aria-label="Model settings sections">
      <button type="button" aria-pressed={tab === "general"} onClick={() => setTab("general")}>General</button>
      <button type="button" aria-pressed={tab === "info"} onClick={() => setTab("info")}>Info</button>
    </Tabs>
    {tab === "general" && <>
      <div className="sampling-mode">
        <Setting title="API access" description="Make this image model available to other harnesses.">
          <Switch checked={draft.enabled} label="Available to harnesses" onChange={() => setDraft({...draft, enabled: !draft.enabled})}/>
        </Setting>
      </div>
      <Field label="Model ID" htmlFor="image-profile-alias" help="Clients use this exact identifier in the model field.">
        <input className="text-input" id="image-profile-alias" value={draft.apiAlias} maxLength={160}
          autoCapitalize="none" spellCheck={false} onChange={event => setDraft({...draft, apiAlias: event.target.value})}/>
      </Field>
      <Field label="Display name" htmlFor="image-profile-name">
        <input className="text-input" id="image-profile-name" value={draft.name} maxLength={160}
          onChange={event => setDraft({...draft, name: event.target.value})}/>
      </Field>
    </>}
    {tab === "info" && (model
      ? <ImageModelInfo model={model} profiles={profiles || [profile]} runtimeReady={runtimeReady}/>
      : <Notice tone="warning">The image model is unavailable.</Notice>)}
  </Modal>;
}
