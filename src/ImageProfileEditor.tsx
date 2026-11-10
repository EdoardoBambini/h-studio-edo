import { useState } from "react";
import { reportFieldError } from "./FieldErrors";
import type { ImageProfile } from "./lib/imageProfiles";
import type { ImageCatalogEntry } from "./lib/types";
import { Button, Field, Modal, Setting, Switch } from "./ui";

export function ImageProfileEditor({profile, model, busy, blockedReason, aliasTaken, onSave, onDelete, onClose}: {
  profile: ImageProfile;
  model?: ImageCatalogEntry;
  busy: boolean;
  blockedReason?: string;
  aliasTaken: (alias: string) => boolean;
  onSave: (profile: ImageProfile) => void;
  onDelete?: () => void;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState(profile);
  const unavailable = model?.repairNeeded || !model;
  const save = () => {
    const apiAlias = draft.apiAlias.trim();
    if (!/^[a-zA-Z0-9_.-]{1,160}$/.test(apiAlias)) {
      reportFieldError("image-profile-alias", "Use up to 160 letters, numbers, hyphens, underscores or periods.");
      return;
    }
    if (aliasTaken(apiAlias)) {
      reportFieldError("image-profile-alias", "This API alias is already in use.");
      return;
    }
    const name = draft.name.trim() || apiAlias;
    if (new TextEncoder().encode(name).length > 320) {
      reportFieldError("image-profile-name", "The display name is too long.");
      return;
    }
    onSave({...draft, apiAlias, name});
  };
  const saveBlocked = blockedReason || (unavailable && draft.enabled ? "The image model is unavailable." : undefined);
  return <Modal title="API profile" description={model?.name || "Image model unavailable"} onClose={onClose}
    footer={<>
      <div style={{marginRight:"auto"}}>
        {onDelete && <Button variant="danger" icon="close" disabled={busy || !!blockedReason}
          disabledReason={blockedReason} onClick={onDelete}>Delete profile</Button>}
      </div>
      <Button onClick={onClose}>Cancel</Button>
      <Button variant="primary" busy={busy} disabled={!!saveBlocked} disabledReason={saveBlocked}
        validate onClick={save}>Save profile</Button>
    </>}>
    <Field label="Display name" htmlFor="image-profile-name">
      <input className="text-input" id="image-profile-name" value={draft.name} maxLength={160}
        onChange={event => setDraft({...draft, name: event.target.value})}/>
    </Field>
    <Field label="API alias" htmlFor="image-profile-alias">
      <input className="text-input" id="image-profile-alias" value={draft.apiAlias} maxLength={160}
        autoCapitalize="none" spellCheck={false} onChange={event => setDraft({...draft, apiAlias: event.target.value})}/>
    </Field>
    <Setting title="Expose profile" description="Make this image model available in hChat and through the image generation API.">
      <Switch checked={draft.enabled} label="Expose image profile" onChange={() => setDraft({...draft, enabled: !draft.enabled})}/>
    </Setting>
  </Modal>;
}
