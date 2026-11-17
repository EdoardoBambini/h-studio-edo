import { useState } from "react";
import { reportFieldError } from "./FieldErrors";
import { imageAspectRatios, imageSizesForRatio, imageSizeForRatio, imageSizeLabel, type ImageProfile } from "./lib/imageProfiles";
import type { ImageCatalogEntry } from "./lib/types";
import { Button, Field, Modal, Notice, Select, Setting, Switch } from "./ui";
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
  const nativeSize = model?.width && model?.height ? {width:model.width,height:model.height} : null;
  const ratioIndex = draft.imageSize ? imageAspectRatios.findIndex(([w,h]) => draft.imageSize!.width*h === draft.imageSize!.height*w) : -1;
  const sizes = ratioIndex >= 0 ? imageSizesForRatio(imageAspectRatios[ratioIndex]) : [];
  if (draft.imageSize && !sizes.some(size => size.width === draft.imageSize?.width && size.height === draft.imageSize?.height)) sizes.unshift(draft.imageSize);
  const sizeValue = draft.imageSize ? `${draft.imageSize.width}x${draft.imageSize.height}` : "";
  const save = () => {
    if (draft.imageSize && ![draft.imageSize.width,draft.imageSize.height].every(side => Number.isInteger(side) && side >= 256 && side <= 1536 && side % 64 === 0)) {
      setTab("general");reportFieldError("image-profile-resolution", "Use dimensions between 256 and 1,536 pixels in multiples of 64.");return;
    }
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
      <div className="two-col-fields">
        <Field label="Default ratio" htmlFor="image-profile-ratio">
          <Select id="image-profile-ratio" value={!draft.imageSize ? "" : ratioIndex >= 0 ? String(ratioIndex) : "custom"} disabled={busy || !!blockedReason}
            onChange={event => {
              if (event.target.value === "custom") return;
              setDraft({...draft, imageSize:event.target.value === "" ? undefined : imageSizeForRatio(imageAspectRatios[Number(event.target.value)],draft.imageSize || nativeSize)});
            }}>
            <option value="">Model default</option>
            {imageAspectRatios.map(([w,h],index) => <option key={index} value={index}>{w}:{h}</option>)}
            {draft.imageSize && ratioIndex < 0 && <option value="custom">{draft.imageSize.width}:{draft.imageSize.height}</option>}
          </Select>
        </Field>
        <Field label="Default size" htmlFor="image-profile-resolution" help="Used when a chat or API request does not specify a size.">
          <Select id="image-profile-resolution" value={sizeValue} disabled={busy || !!blockedReason}
            onChange={event => {
              const [width,height] = event.target.value.split("x").map(Number);
              setDraft({...draft,imageSize:event.target.value ? {width,height} : undefined});
            }}>
            <option value="">Model default{nativeSize ? ` · ${imageSizeLabel(nativeSize)}` : ""}</option>
            {(draft.imageSize ? sizes : imageSizesForRatio([1,1])).map(size => <option key={`${size.width}x${size.height}`} value={`${size.width}x${size.height}`}>{imageSizeLabel(size)}</option>)}
          </Select>
        </Field>
      </div>
    </>}
    {tab === "info" && (model
      ? <ImageModelInfo model={model} profiles={profiles || [profile]} runtimeReady={runtimeReady}/>
      : <Notice tone="warning">The image model is unavailable.</Notice>)}
  </Modal>;
}
