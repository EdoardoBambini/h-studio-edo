import { useEffect, useRef, useState, type ReactNode } from "react";
import { api } from "./lib/bridge";
import {
  imageGenerationLocalChoices, imageGenerationSkillDraft, imageGenerationSkillDirty, imageGenerationSkillInput, ImageGenerationSkillFieldError,
  type ImageGenerationLocalChoice, type ImageGenerationSkillConfig, type ImageGenerationSkillDraft,
} from "./lib/imageGenerationSkill";
import { useAutomaticReadRetry } from "./lib/useAutomaticReadRetry";
import { reportFieldError } from "./FieldErrors";
import { Button, Field, Modal, Select } from "./ui";
import { Spinner } from "./Spinner";

const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);

export function ImageGenerationSkillFields({draft, saved, choices, runtimeReady, busy = false, onChange}: {
  draft: ImageGenerationSkillDraft;
  saved: ImageGenerationSkillConfig;
  choices: readonly ImageGenerationLocalChoice[];
  runtimeReady?: boolean;
  busy?: boolean;
  onChange: (draft: ImageGenerationSkillDraft) => void;
}) {
  const selected = choices.find(choice => choice.id === draft.localProfileId);
  const available = choices.some(choice => !choice.unavailable);
  const profileHelp = selected?.unavailable || (draft.localProfileId && !selected
    ? "This configuration is unavailable. Choose another configuration or add one in Models."
    : !available ? "Install an image model and create its configuration in Models."
    : "Uses the saved settings for this configuration when a chat generates an image.");
  return <fieldset className="image-skill-settings-fields" disabled={busy}>
    <Field label="Generation source"><Select id="image-skill-source" value={draft.source} disabled={busy}
      onChange={event => onChange({...draft, source: event.target.value as ImageGenerationSkillDraft["source"]})}>
      <option value="local">Local</option><option value="remote">Remote</option>
    </Select></Field>
    {draft.source === "local" ? <>
      <Field label="Image model configuration" help={profileHelp}>
        <Select id="image-skill-profile" value={draft.localProfileId} disabled={busy || !available}
          optionDescriptions={Object.fromEntries(choices.map(choice => [choice.id, choice.unavailable || choice.description]))}
          onChange={event => onChange({...draft, localProfileId: event.target.value})}>
          <option value="" disabled>Choose a configuration</option>
          {!!draft.localProfileId && !selected && <option value={draft.localProfileId} disabled>Unavailable configuration</option>}
          {choices.map(choice => <option key={choice.id} value={choice.id} disabled={!!choice.unavailable}>{choice.name}{choice.unavailable ? " · Unavailable" : ""}</option>)}
        </Select>
      </Field>
      {runtimeReady === false && <p className="form-help">The image runtime is not ready. Install or repair it before generating images.</p>}
    </> : <>
      <Field label="Image endpoint URL" help="The full OpenAI-compatible image generation URL, for example https://example.com/v1/images/generations.">
        <input id="image-skill-url" className="text-input" type="url" required placeholder="https://example.com/v1/images/generations"
          value={draft.remoteUrl} autoComplete="off" spellCheck={false} onChange={event => onChange({...draft, remoteUrl: event.target.value})}/>
      </Field>
      <Field label="Remote model" help="Optional. Use the model identifier required by your image service.">
        <input id="image-skill-model" className="text-input" value={draft.remoteModel} placeholder="Optional" autoComplete="off" spellCheck={false}
          onChange={event => onChange({...draft, remoteModel: event.target.value})}/>
      </Field>
      <Field label="API key" help={saved.hasApiKey ? "A key is saved on this computer. A blank field keeps it only when the endpoint stays the same." : "Optional. Use the key supplied by your image service."}>
        <input id="image-skill-api-key" className="text-input" type="password" value={draft.apiKey} autoComplete="new-password" spellCheck={false}
          placeholder={saved.hasApiKey ? "Saved key" : "Optional"} onChange={event => onChange({...draft, apiKey: event.target.value, removeApiKey: false})}/>
      </Field>
      {saved.hasApiKey && !draft.apiKey && <label className="integration-trust integration-token-remove"><input type="checkbox" checked={draft.removeApiKey}
        onChange={event => onChange({...draft, removeApiKey: event.target.checked})}/><span>Remove saved API key</span></label>}
    </>}
  </fieldset>;
}

export function ImageGenerationSkillSettings({title, native, headerActions, children, instructions, onClose, onNotify, onSaved}: {
  title: string; native: boolean; headerActions?: ReactNode; children: ReactNode; instructions?: ReactNode;
  onClose: () => void; onNotify: (text: string, error?: boolean) => void; onSaved?: () => void;
}) {
  const [saved, setSaved] = useState<ImageGenerationSkillConfig | null>(null);
  const [draft, setDraft] = useState<ImageGenerationSkillDraft | null>(null);
  const [choices, setChoices] = useState<ImageGenerationLocalChoice[]>([]);
  const [runtimeReady, setRuntimeReady] = useState<boolean>();
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [discarding, setDiscarding] = useState(false);
  const [retry, setRetry] = useState(0);
  const mounted = useRef(true), savePending = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  useEffect(() => {
    if (!native) { setLoading(false); setLoadError("Image generation settings are available in the desktop app."); return; }
    let cancelled = false;
    setLoading(true); setLoadError(null);
    void Promise.all([api.imageGenerationSkillGet(), api.getSettings(), api.getSnapshot()]).then(([config, settings, snapshot]) => {
      if (cancelled || !mounted.current) return;
      setSaved(config); setDraft(imageGenerationSkillDraft(config));
      setChoices(imageGenerationLocalChoices(settings.imageProfiles || [], snapshot.imageModels || []));
      setRuntimeReady(snapshot.imageRuntimeReady);
    }).catch(error => { if (!cancelled && mounted.current) setLoadError(errorText(error)); })
      .finally(() => { if (!cancelled && mounted.current) setLoading(false); });
    return () => { cancelled = true; };
  }, [native, retry]);
  useAutomaticReadRetry({enabled: native, identity: "image-generation-skill", error: loadError, pending: loading,
    retry: () => setRetry(value => value + 1)});
  const dirty = !!saved && !!draft && imageGenerationSkillDirty(draft, saved);
  const close = () => { if (savePending.current) return; if (dirty) setDiscarding(true); else onClose(); };
  const save = async () => {
    if (!draft || savePending.current) return;
    setSaveError(null);
    try {
      const config = imageGenerationSkillInput(draft, choices, saved || undefined);
      savePending.current = true; setSaving(true);
      const result = await api.imageGenerationSkillSave(config);
      if (!mounted.current) return;
      setSaved(result); setDraft(imageGenerationSkillDraft(result));
      window.dispatchEvent(new Event("hstudio-integrations-changed"));
      onSaved?.();
      onNotify("Image generation settings saved.");
    } catch (error) {
      if (!mounted.current) return;
      if (error instanceof ImageGenerationSkillFieldError) reportFieldError(error.field, error.message);
      else setSaveError(errorText(error));
    } finally { savePending.current = false; if (mounted.current) setSaving(false); }
  };
  const localUnavailable = draft?.source === "local" && !choices.some(choice => choice.id === draft.localProfileId && !choice.unavailable);
  return <>
    <Modal title={title} className="plugin-details-dialog image-skill-dialog" onClose={close} headerActions={headerActions}
      footer={<><Button disabled={saving} onClick={close}>{dirty ? "Cancel" : "Done"}</Button><Button variant="primary" busy={saving}
        disabled={loading || !draft || !dirty || localUnavailable} disabledReason={localUnavailable ? "Choose an installed image model configuration first." : undefined}
        validate onClick={() => void save()}>Save changes</Button></>}>
      {children}
      <section className="extension-detail-section image-skill-settings" aria-label="Image generation settings"><h3>Image generation</h3>
        {loading ? <p className="plugins-catalog-status" role="status"><Spinner/>Reading settings…</p>
          : loadError ? <div className="integration-search-error" role="alert"><span>{loadError}</span>{native && <Button small onClick={() => setRetry(value => value + 1)}>Try again</Button>}</div>
          : saved && draft && <ImageGenerationSkillFields draft={draft} saved={saved} choices={choices} runtimeReady={runtimeReady} busy={saving}
            onChange={value => {setDraft(value); setSaveError(null);}}/>}
        {saveError && <p className="image-skill-save-error" role="alert">{saveError}</p>}
      </section>
      {instructions}
    </Modal>
    {discarding && <Modal title="Discard image generation changes?" description="Your changes have not been saved." className="integration-auth-dialog" onClose={() => setDiscarding(false)}
      footer={<><Button onClick={() => setDiscarding(false)}>Keep editing</Button><Button variant="danger" onClick={onClose}>Discard changes</Button></>}/>}
  </>;
}
