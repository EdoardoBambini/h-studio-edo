import { reportFieldError } from "./FieldErrors";
import { useEffect, useRef, useState } from "react";
import { api } from "./lib/bridge";
import { DeviceSelect, GpuLayersSelect } from "./InferenceControls";
import { draftCandidates, draftMethodLabel } from "./lib/draftModels";
import { ProfileMemoryPreview } from "./ProfileMemoryPreview";
import type { RuntimeDeviceReport } from "./lib/runtimeDevices";
import { AUTO_CONTEXT, contextLabel, declaredModelContext, resolveModelContext } from "./lib/modelContext";
import type {
  ModelDefaults,
  ModelProfile,
  ScannedModel,
  Settings,
  AppSnapshot,
  AuxiliaryChoice,
  ProfileAuxiliaries,
  DraftProfile,
} from "./lib/types";
import {
  Button,
  Field,
  Modal,
  Switch,
  Setting,
  Select,
  ControlHint,
} from "./ui";
export const CONTEXT_PRESETS = [4096, 8192, 16384, 32768, 65536, 131072];
const SAMPLING_FIELDS = [
  "temperature",
  "topP",
  "topK",
  "minP",
  "repeatPenalty",
] as const;
type AuxiliaryMode = "auto" | "manual" | "off";
const emptyDraft = (specType: DraftProfile["specType"] = "draft-simple"): DraftProfile => ({
  specType, modelPath: "", draftMax: 4, gpuLayers: null, device: null, sampling: "greedy",
});
const fileName = (path: string) => path.split(/[\\/]/).at(-1) || path;

export function profileAuxiliaryModes(profile: ModelProfile) {
  return {
    vision: profile.visionMode ?? (profile.projectorPath ? "manual" : "off"),
    acceleration: profile.accelerationMode ?? (profile.draft ? "manual" : "off"),
  } as const;
}

export function recommendedDraft(choice?: AuxiliaryChoice | null, saved?: DraftProfile | null): DraftProfile | null {
  if (!choice || choice.kind === "vision" || (!choice.embedded && !choice.localPath)) return saved ?? null;
  const embedded = choice.kind === "draft-mtp" && choice.embedded === true;
  const modelPath = embedded ? "" : choice.localPath || "";
  if (!embedded && !modelPath) return saved ?? null;
  return saved?.specType === choice.kind && saved.modelPath === modelPath && !!saved.embedded === embedded
    ? saved
    : { ...emptyDraft(choice.kind), modelPath, embedded };
}

function AuxiliaryModeSelect({ id, label, mode, canAuto, autoDescription, onChange }: {
  id: string; label: string; mode: AuxiliaryMode; canAuto: boolean; autoDescription: string;
  onChange: (mode: AuxiliaryMode) => void;
}) {
  return <Select id={id} aria-label={label} value={mode} onChange={(event) => onChange(event.target.value as AuxiliaryMode)}
    optionDescriptions={{ auto: autoDescription, manual: "Choose the file or method for this profile.", off: "Disable this feature for the profile." }}>
    <option value="auto" disabled={!canAuto && mode !== "auto"}>Auto</option>
    <option value="manual">Manual</option>
    <option value="off">Off</option>
  </Select>;
}

function AuxiliaryFilePicker({ id, label, help, path, files, choosing, onChange, onBrowse }: {
  id: string; label: string; help?: string; path: string; files: ScannedModel[]; choosing: boolean;
  onChange: (path: string) => void; onBrowse: () => void;
}) {
  return <>
    <Field label={label} help={help} htmlFor={id}>
      <div className="form-row">
        <input id={id} className="text-input" value={path} placeholder="Choose a compatible GGUF file"
          onChange={(event) => onChange(event.target.value)} />
        <Button icon="folder" busy={choosing} onClick={onBrowse}>Browse</Button>
      </div>
    </Field>
    {files.length > 0 && <Field label="From scanned files">
      <Select id={`${id}-scanned`} value={files.some((file) => file.path === path) ? path : ""}
        onChange={(event) => { if (event.target.value) onChange(event.target.value); }}>
        <option value="" disabled hidden>Select a file…</option>
        {files.map((file) => <option key={file.path} value={file.path}>{fileName(file.path)}</option>)}
      </Select>
    </Field>}
  </>;
}
type SamplingValues = Pick<ModelProfile, (typeof SAMPLING_FIELDS)[number]>;
export function usesModelSamplingDefaults(profile: SamplingValues) {
  return SAMPLING_FIELDS.every((field) => profile[field] == null);
}
export function initialCustomSampling(
  profile: SamplingValues,
  defaults?: ModelDefaults,
): SamplingValues {
  return Object.fromEntries(
    SAMPLING_FIELDS.map((field) => [
      field,
      profile[field] ?? defaults?.[field] ?? null,
    ]),
  ) as SamplingValues;
}
export function samplingProfileForSave(
  profile: ModelProfile,
  modelDefault: boolean,
): ModelProfile {
  return modelDefault
    ? {
        ...profile,
        ...Object.fromEntries(SAMPLING_FIELDS.map((field) => [field, null])),
      }
    : profile;
}
export function newProfile(
  model: ScannedModel,
  _appContext = AUTO_CONTEXT,
): ModelProfile {
  return {
    id: crypto.randomUUID(),
    apiAlias: model.id,
    name: model.name,
    modelPath: model.path,
    enabled: true,
    contextSize: null,
    reasoning: "auto",
    reasoningBudget: null,
    reasoningEffort: null,
    temperature: null,
    topP: null,
    topK: null,
    minP: null,
    repeatPenalty: null,
    gpuLayers: null,
    device: null,
    projectorPath: null,
    visionMode: "off",
    accelerationMode: "off",
    draft: null,
    lora: null,
    flashAttention: null,
    fit: null,
  };
}
export function ProfileEditor({
  profile,
  settings,
  library,
  hardware = null,
  runtimeReport = null,
  downloadQueueReady = true,
  busy,
  saveBlockedReason,
  deleteBlockedReason,
  onSave,
  onDelete,
  onClose,
}: {
  profile: ModelProfile;
  settings: Settings;
  library: ScannedModel[];
  hardware?: AppSnapshot["system"] | null;
  runtimeReport?: RuntimeDeviceReport | null;
  downloadQueueReady?: boolean;
  busy: boolean;
  saveBlockedReason?: (profile: ModelProfile) => string | undefined;
  deleteBlockedReason?: string;
  onSave: (profile: ModelProfile) => void;
  onDelete?: () => void;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState<ModelProfile>(structuredClone(profile));
  const [tab, setTab] = useState("profile");
  const [modelDefault, setModelDefault] = useState(
    usesModelSamplingDefaults(profile),
  );
  const [customSamplingInitialized, setCustomSamplingInitialized] = useState(
    !usesModelSamplingDefaults(profile),
  );
  const [choosing, setChoosing] = useState<"draft" | "lora" | null>(null);
  const [effortOverride, setEffortOverride] = useState(
    profile.reasoningEffort != null,
  );
  const creating = !settings.modelProfiles.some((item) => item.id === profile.id);
  const initialModes = profileAuxiliaryModes(profile);
  const [visionMode, setVisionMode] = useState<AuxiliaryMode>(initialModes.vision);
  const [accelerationMode, setAccelerationMode] = useState<AuxiliaryMode>(initialModes.acceleration);
  const [recommendations, setRecommendations] = useState<ProfileAuxiliaries | null>(null);
  const [recommendationsPending, setRecommendationsPending] = useState(true);
  const [recommendationsError, setRecommendationsError] = useState(false);
  const touchedModes = useRef({ vision: false, acceleration: false });
  // The snapshot refreshes while Models is open. Re-evaluate when an auxiliary
  // arrives, without repeating disk checks for unchanged snapshots.
  const auxiliaryRevision = library.filter((file) => file.isAuxiliary || file.path === profile.modelPath)
    .map((file) => `${file.path}:${file.sizeBytes}:${file.modifiedAt}:${file.error || ""}`).sort().join("\n");
  useEffect(() => {
    if (!downloadQueueReady) return;
    let active = true;
    setRecommendationsPending(true);
    void api.profileAuxiliaries(profile.modelPath).then((next) => {
      if (!active) return;
      setRecommendations(next);
      setRecommendationsError(false);
      if (creating) {
        if (!touchedModes.current.vision && next.visionEnabledByDefault && next.vision?.localPath)
          setVisionMode("auto");
        if (!touchedModes.current.acceleration && next.accelerationEnabledByDefault && recommendedDraft(next.acceleration))
          setAccelerationMode("auto");
      }
    }).catch(() => {
      if (active) setRecommendationsError(true);
    }).finally(() => {
      if (active) setRecommendationsPending(false);
    });
    return () => { active = false; };
  }, [profile.modelPath, creating, auxiliaryRevision, downloadQueueReady]);
  const model = library.find((file) => file.path === profile.modelPath);
  const automaticProjector = recommendations?.vision?.localPath ??
    (profile.visionMode === "auto" ? profile.projectorPath : null) ?? null;
  const automaticDraft = recommendedDraft(recommendations?.acceleration,
    profile.accelerationMode === "auto" ? profile.draft : null);
  const embeddedMtp = model?.capabilities?.embeddedMtp === true || !!automaticDraft?.embedded || !!draft.draft?.embedded;
  const visionRecommendation = automaticProjector ? fileName(automaticProjector) : recommendationsPending ? "Checking for a matching projector…"
    : recommendationsError ? "The installed projector could not be checked." : "Download a matching projector in Models to use Auto.";
  const accelerationRecommendation = automaticDraft ? (automaticDraft.embedded ? "MTP built into this model"
    : `${draftMethodLabel(automaticDraft.specType)} · ${fileName(automaticDraft.modelPath)}`)
    : recommendationsPending ? "Checking for a compatible draft…"
    : recommendationsError ? "The installed draft could not be checked." : "Download a compatible draft in Models to use Auto.";
  const effectiveProfile: ModelProfile = {
    ...draft,
    visionMode,
    accelerationMode,
    projectorPath: visionMode === "auto" ? automaticProjector : visionMode === "manual" ? draft.projectorPath || null : null,
    draft: accelerationMode === "auto" ? automaticDraft : accelerationMode === "manual" ? draft.draft : null,
  };
  const showExternalDraft = accelerationMode === "manual" ? !effectiveProfile.draft?.embedded
    : !!effectiveProfile.draft && !effectiveProfile.draft.embedded;
  const modelMaximum = declaredModelContext(model?.contextLength);
  const effectiveContext = resolveModelContext(draft, settings.contextSize, model);
  const manualDraft = draft.draft ?? emptyDraft();
  const scannedDrafts = draftCandidates(library, manualDraft.specType, draft.modelPath);
  const visionProjectors = library.filter((file) =>
    file.role === "projector" && file.capabilities?.imageInput === true && !file.error && !file.compatibilityError
  );
  const adapters = library.filter((file) => file.role === "adapter" && !file.error && !file.compatibilityError);
  const inheritedContext = resolveModelContext({ contextSize: null }, settings.contextSize, model);
  const contextChoices = [
    ...new Set([
      ...CONTEXT_PRESETS,

    ]),
  ]
    .filter(
      (value) =>
        value === draft.contextSize || !modelMaximum || value < modelMaximum,
    )
    .sort((a, b) => a - b);

  const set = <K extends keyof ModelProfile>(key: K, value: ModelProfile[K]) =>
    setDraft((p) => ({ ...p, [key]: value }));
  const editDraft = (patch: Partial<DraftProfile>) =>
    setDraft((current) => ({ ...current, draft: { ...(current.draft ?? emptyDraft()), ...patch } }));
  const profileForSave = (): ModelProfile => ({
    ...samplingProfileForSave(effectiveProfile, modelDefault),
    reasoningEffort: effortOverride ? draft.reasoningEffort?.trim() || null : null,
    apiAlias: draft.apiAlias.trim(),
    name: draft.name.trim() || draft.apiAlias,
  });
  const blockedSave = saveBlockedReason?.(profileForSave()) ||
    (creating && recommendationsPending ? "Checking available model auxiliaries." : undefined);
  const changeVisionMode = (mode: AuxiliaryMode) => {
    touchedModes.current.vision = true;
    setVisionMode(mode);
    if (mode === "manual" && !draft.projectorPath && automaticProjector) set("projectorPath", automaticProjector);
  };
  const changeAccelerationMode = (mode: AuxiliaryMode) => {
    touchedModes.current.acceleration = true;
    setAccelerationMode(mode);
    if (mode === "manual" && !draft.draft) set("draft", automaticDraft || emptyDraft());
  };
  const setBuiltInMtp = (enabled: boolean) => {
    touchedModes.current.acceleration = true;
    if (enabled && !draft.draft?.embedded) set("draft", { ...emptyDraft("draft-mtp"), embedded: true });
    setAccelerationMode(enabled ? "manual" : "off");
  };
  const chooseExternalDraft = () => {
    touchedModes.current.acceleration = true;
    if (!draft.draft || draft.draft.embedded)
      set("draft", automaticDraft && !automaticDraft.embedded ? automaticDraft : emptyDraft());
    setAccelerationMode("manual");
  };
  const chooseFile = async (kind: "draft" | "lora") => {
    setChoosing(kind);
    try {
      const path = await api.chooseGgufFile();
      if (path)
        setDraft((p) => ({
          ...p,
          ...(kind === "draft" ? { draft: { ...(p.draft ?? emptyDraft()), modelPath: path } }
            : kind === "lora" && p.lora ? { lora: { ...p.lora, modelPath: path } } : {}),
        }));
    } catch (e) {
      reportFieldError(`${kind}-gguf`, String(e));
    } finally {
      setChoosing(null);
    }
  };
  const save = () => {
    if (busy || blockedSave) return;
    if (!/^[A-Za-z0-9_.-]{1,160}$/.test(draft.apiAlias.trim())) {
      setTab("profile");
      reportFieldError("api-alias",
        "Use a unique alias of 1–160 ASCII letters, digits, dots, underscores or hyphens.",
      );
      return;
    }
    if (settings.modelProfiles.some(profile => profile.id !== draft.id && profile.apiAlias === draft.apiAlias.trim())) {
      setTab("profile"); reportFieldError("api-alias", "This API alias is already in use."); return;
    }
    for (const [field, layers] of [["gpu-layers", draft.gpuLayers], ["draft-gpu-layers", effectiveProfile.draft?.gpuLayers]] as const) {
      if (layers != null && !/^(all|auto|[0-9]+)$/.test(layers)) {
        setTab(field.startsWith("draft") ? "draft" : "gpu"); reportFieldError(field, "Use all, auto or a non-negative number of layers."); return;
      }
    }
    if (visionMode === "manual" && !effectiveProfile.projectorPath?.trim()) {
      setTab("profile");
      reportFieldError("vision-gguf", "Choose a vision projector GGUF file.");
      return;
    }
    if (accelerationMode === "manual" && (!effectiveProfile.draft || (!effectiveProfile.draft.embedded && !effectiveProfile.draft.modelPath.trim()))) {
      reportFieldError("draft-gguf", "Choose a draft GGUF file.");
      setTab("draft");
      return;
    }
    if (draft.lora && (!draft.lora.modelPath.trim() || !Number.isFinite(draft.lora.scale) || !draft.lora.scale || Math.abs(draft.lora.scale) > 10)) {
      setTab("lora");
      if (!draft.lora.modelPath.trim()) reportFieldError("lora-gguf", "Choose a LoRA adapter GGUF file.");
      else reportFieldError("lora-scale", "Enter a nonzero strength from −10 to 10.");
      return;
    }
    if (effortOverride && !draft.reasoningEffort?.trim()) {
      reportFieldError("fallback-effort",
        "Enter an effort value supported by this model, or choose From request/model.",
      );
      setTab("reasoning");
      return;
    }
    const levels = model?.capabilities?.reasoningEffortLevels;
    if (
      effortOverride &&
      levels?.length &&
      !levels.includes(draft.reasoningEffort?.trim() || "")
    ) {
      reportFieldError("fallback-effort", "Choose an effort declared by this model’s chat template.");
      setTab("reasoning");
      return;
    }
    onSave(profileForSave());
  };
  const numeric = (
    key:
      | "contextSize"
      | "reasoningBudget"
      | "temperature"
      | "topP"
      | "topK"
      | "minP"
      | "repeatPenalty",
    label: string,
    help: string,
    min: number,
    max?: number,
    step?: number,
  ) => (
    <Field label={label} help={help}>
      <input
        id={label.toLowerCase().replaceAll(" ", "-")}
        className="text-input"
        type="number"
        value={draft[key] ?? ""}
        placeholder="Inherit default"
        min={min}
        max={max}
        step={step || 1}
        onChange={(e) =>
          set(key, e.target.value === "" ? null : Number(e.target.value))
        }
      />
    </Field>
  );
  return (
    <Modal
      title="API profile"
      description={profile.modelPath}
      onClose={onClose}
      footer={
        <>
          <div style={{ marginRight: "auto" }}>
            {onDelete && (
              <Button
                variant="danger"
                icon="close"
                disabled={busy || !!deleteBlockedReason}
                disabledReason={deleteBlockedReason || "A profile is being saved."}
                onClick={onDelete}
              >
                Delete profile
              </Button>
            )}
          </div>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" busy={busy} disabled={!!blockedSave} disabledReason={blockedSave} validate onClick={save}>
            Save profile
          </Button>
        </>
      }
    >
      <div className="tabs" role="group" aria-label="Profile sections">
        {[
          ["profile", "Profile"],
          ["reasoning", "Reasoning"],
          ["sampling", "Sampling"],
          ["gpu", "GPU"],
          ["draft", "Acceleration"],
          ["lora", "LoRA"],
        ].map(([key, label]) => (
          <button
            key={key}
            type="button"
            aria-pressed={tab === key}
            onClick={() => setTab(key)}
          >
            {label}
          </button>
        ))}
      </div>
      {tab === "profile" && (
        <>
          <ProfileMemoryPreview profile={effectiveProfile} settings={settings} library={library} hardware={hardware} runtimeReport={runtimeReport} />
          <Field
            label="API alias"
            help="Clients use this exact identifier in the model field."
          >
            <input
              id="api-alias"
              className="text-input"
              value={draft.apiAlias}
              onChange={(e) => set("apiAlias", e.target.value)}
            />
          </Field>
          <Field label="Display name">
            <input
              id="display-name"
              className="text-input"
              value={draft.name}
              onChange={(e) => set("name", e.target.value)}
            />
          </Field>
          <Field
            label="Context window"
            help={modelMaximum ? `This GGUF declares a maximum of ${modelMaximum.toLocaleString()} tokens.` : "The GGUF header does not declare a usable context limit. The engine determines its allocation when the model loads."}
          >
            <Select
              id="context-window"
              custom={{suffix: "tokens", min: 512, max: 2097152}}
              value={draft.contextSize ?? ""}
              onChange={(event) =>
                set(
                  "contextSize",
                  event.target.value ? Number(event.target.value) : null,
                )
              }
            >
              <option value="">
                Provider default · {settings.contextSize === AUTO_CONTEXT ? "Auto · " : settings.contextSize === 0 ? "Model limit · " : ""}{inheritedContext === null ? "determined when loaded" : contextLabel(inheritedContext)}
              </option>
              <option value={AUTO_CONTEXT}>Auto · Fit to available memory</option>
              <option value="0">Model limit · {modelMaximum === null ? "determined when loaded" : contextLabel(modelMaximum)}</option>
              {contextChoices.map((value) => (
                <option key={value} value={value}>
                  {value.toLocaleString()} tokens
                  {value === modelMaximum ? " · fixed" : ""}
                </option>
              ))}
            </Select>
          </Field>
          {modelMaximum &&
            effectiveContext !== null && effectiveContext > modelMaximum && (
              <p className="form-help">
                This allocation exceeds the GGUF training limit. Select a
                smaller context unless you have verified extended-context
                settings.
              </p>
            )}
          <p className="profile-context-note">
            Auto lets the provider fit the context to available memory when loading.
            Provider default follows Settings. Model limit requests the full GGUF
            context. A larger fixed context reserves more memory; it does not
            improve short answers.
          </p>
          <div className="profile-auxiliary-fields">
            <Field label="Vision" help={visionMode === "auto" ? visionRecommendation : undefined}>
              <AuxiliaryModeSelect id="vision-mode" label="Vision" mode={visionMode} canAuto={!!automaticProjector}
                autoDescription={visionRecommendation} onChange={changeVisionMode} />
            </Field>
            {visionMode === "manual" && <Field label="Vision projector" help="Choose the mmproj published for this model. Add its folder in Models to make the file available here.">
              <Select id="vision-gguf" value={draft.projectorPath || ""} onChange={(event) => set("projectorPath", event.target.value || null)}>
                <option value="" disabled hidden>Choose a projector…</option>
                {draft.projectorPath && !visionProjectors.some((file) => file.path === draft.projectorPath) &&
                  <option value={draft.projectorPath}>Unavailable · {fileName(draft.projectorPath)}</option>}
                {visionProjectors.map((file) => <option key={file.path} value={file.path}>{fileName(file.path)} · {file.path}</option>)}
              </Select>
            </Field>}
          </div>
          <Setting
            title="Expose through API"
            description="The provider loads this profile when a client requests its alias."
          >
            <Switch
              label="Expose through API"
              checked={draft.enabled}
              onChange={() => set("enabled", !draft.enabled)}
            />
          </Setting>
          <p className="form-help" style={{ marginTop: 15 }}>
            Different profiles can use the same GGUF file with separate aliases,
            context allocations, vision projectors, draft settings, and LoRA adapters.
          </p>
        </>
      )}
      {tab === "reasoning" && (
        <>
          <Field
            label="Reasoning mode"
            help="The default follows the model template. On and Off configure its thinking-mode fallback where supported."
          >
            <Select
              id="reasoning-mode"
              value={draft.reasoning}
              onChange={(e) =>
                set("reasoning", e.target.value as ModelProfile["reasoning"])
              }
            >
              <option value="auto">From model template</option>
              <option value="on">On</option>
              <option value="off">Off</option>
            </Select>
          </Field>
          {numeric(
            "reasoningBudget",
            "Reasoning budget",
            "Leave empty to inherit the runtime default. Use -1 for an unrestricted budget.",
            -1,
          )}
          <Field
            label="Reasoning effort"
            help="A request can set reasoning_effort. A profile fallback is used only when the request omits it."
          >
            <Select
              id="reasoning-effort"
              value={effortOverride ? "fallback" : ""}
              onChange={(event) => {
                const enabled = event.target.value === "fallback";
                setEffortOverride(enabled);
                if (!enabled) set("reasoningEffort", null);
              }}
            >
              <option value="">From request/model</option>
              <option value="fallback">Set a profile fallback</option>
            </Select>
          </Field>
          {effortOverride && (
            <Field
              label="Fallback effort"
              help="Use a value understood by this model’s chat template; values are model-specific."
            >
              {model?.capabilities?.reasoningEffortLevels?.length ? (
                <Select
                  id="fallback-effort"
                  value={draft.reasoningEffort ?? ""}
                  onChange={(event) =>
                    set("reasoningEffort", event.target.value || null)
                  }
                >
                  <option value="">Choose a supported effort</option>
                  {model.capabilities.reasoningEffortLevels.map((level) => (
                    <option key={level} value={level}>
                      {level}
                      {level === model.capabilities?.reasoningEffortDefault
                        ? " (model default)"
                        : ""}
                    </option>
                  ))}
                </Select>
              ) : (
                <input
                  id="fallback-effort"
                  className="text-input"
                  value={draft.reasoningEffort ?? ""}
                  placeholder="Supported values could not be determined"
                  onChange={(event) =>
                    set("reasoningEffort", event.target.value || null)
                  }
                />
              )}
            </Field>
          )}
          {model?.capabilities?.source === "gguf-chat-template" && (
            <div className="profile-capabilities">
              <span>Template hints from GGUF</span>
              <BadgeLine
                label="Thinking toggle"
                available={model.capabilities.thinkingToggle}
              />
              <BadgeLine
                label="Effort"
                available={model.capabilities.reasoningEffort}
              />
            </div>
          )}
        </>
      )}
      {tab === "sampling" && (
        <>
          <div className="sampling-mode">
            <Setting
              title="Model default"
              description="Use GGUF defaults where stored, otherwise the engine fallback. Client requests can still supply their own sampling settings."
            >
              <Switch
                label="Model default"
                checked={modelDefault}
                onChange={() => {
                  if (modelDefault && !customSamplingInitialized) {
                    setDraft((current) => ({
                      ...current,
                      ...initialCustomSampling(current, model?.modelDefaults),
                    }));
                    setCustomSamplingInitialized(true);
                  }
                  setModelDefault(!modelDefault);
                }}
              />
            </Setting>
          </div>
          <p className="sampling-intro">
            {modelDefault
              ? "Values and scales below are read-only. Missing GGUF values remain unknown."
              : "Set profile fallbacks below. Leave a field empty to retain its model/runtime default; request values take priority."}
          </p>
          <div className="sampling-controls">
            <SamplingControl
              label="Temperature"
              modelDefaultMode={modelDefault}
              value={draft.temperature}
              modelDefault={model?.modelDefaults?.temperature}
              min={0}
              max={5}
              step={0.05}
              low="Lower randomness"
              high="Higher randomness"
              help="0 chooses the highest-scoring token. Higher values spread probability across candidates."
              onChange={(value) => set("temperature", value)}
            />
            <SamplingControl
              label="Top P"
              modelDefaultMode={modelDefault}
              value={draft.topP}
              modelDefault={model?.modelDefaults?.topP}
              min={0}
              max={1}
              step={0.01}
              low="Smaller nucleus"
              high="Larger nucleus"
              help="Keep the smallest candidate set that reaches this cumulative probability."
              onChange={(value) => set("topP", value)}
            />
            <SamplingControl
              label="Top K"
              modelDefaultMode={modelDefault}
              value={draft.topK}
              modelDefault={model?.modelDefaults?.topK}
              min={0}
              max={100000}
              sliderMax={200}
              step={1}
              low="Fewer candidates"
              high="More candidates"
              help="0 disables this candidate cap. The slider covers 0–200; larger values can be typed."
              onChange={(value) => set("topK", value)}
            />
            <SamplingControl
              label="Min P"
              modelDefaultMode={modelDefault}
              value={draft.minP}
              modelDefault={model?.modelDefaults?.minP}
              min={0}
              max={1}
              step={0.01}
              low="Keep more candidates"
              high="Filter more candidates"
              help="Drop tokens below this fraction of the highest token probability. 0 disables the filter."
              onChange={(value) => set("minP", value)}
            />
            <SamplingControl
              label="Repeat penalty"
              modelDefaultMode={modelDefault}
              value={draft.repeatPenalty}
              modelDefault={model?.modelDefaults?.repeatPenalty}
              min={0}
              max={10}
              sliderMin={0.5}
              sliderMax={2}
              step={0.01}
              low="Encourage repetition"
              high="Discourage repetition"
              help="1 is neutral. Values above 1 penalize previously used tokens; this does not guarantee fewer repeated phrases."
              onChange={(value) => set("repeatPenalty", value)}
            />
          </div>
        </>
      )}
      {tab === "gpu" && (
        <>
          <div className="two-col-fields">
            <Field
              label="Flash attention"
              help="DFlash inherits On; other profiles inherit the runtime default."
            >
              <Select
                id="flash-attention"
                value={draft.flashAttention ?? ""}
                onChange={(e) =>
                  set(
                    "flashAttention",
                    (e.target.value as ModelProfile["flashAttention"]) || null,
                  )
                }
              >
                <option value="">Inherit default</option>
                <option value="auto">Auto</option>
                <option value="on">On</option>
                <option value="off">Off</option>
              </Select>
            </Field>
            <Field
              label="Memory fitting"
              help="Auto fits whichever allocation is automatic: context, GPU layers, or both. Fully fixed allocations disable fitting. Off preserves the requested allocation without fitting."
            >
              <Select
                id="memory-fitting"
                value={draft.fit ?? ""}
                onChange={(e) =>
                  set("fit", (e.target.value as ModelProfile["fit"]) || null)
                }
              >
                <option value="">Auto · Follow allocation settings</option>
                <option value="on">On · Automatic allocations only</option>
                <option value="off">Off</option>
              </Select>
            </Field>
          </div>
          <Field
            label="GPU layers"
            help="All allows offloading every layer. Auto lets the provider choose. Custom sets a maximum; 0 keeps layers on the CPU."
          >
            <GpuLayersSelect
              id="gpu-layers"
              value={draft.gpuLayers ?? ""}
              inherit={settings.gpuLayers}
              onChange={(value) => set("gpuLayers", value || null)}
            />
          </Field>
          <Field
            label="Device"
            help="Use the provider default or choose a device for this profile."
          >
            <DeviceSelect
              id="device"
              configurationKey={JSON.stringify([settings.runnerPath, settings.vulkanMemoryWorkaround, settings.cudaLargerLaunchQueues])}
              value={draft.device ?? ""}
              identities={draft.deviceIdentities}
              inherit={settings.device}
              inheritIdentities={settings.deviceIdentities}
              onChange={(value, identities) => setDraft(current => ({...current, device: value || null, deviceIdentities: identities}))}
            />
          </Field>
        </>
      )}
      {tab === "draft" && (
        <div className="profile-auxiliary-fields">
          {embeddedMtp && !showExternalDraft ? <>
            <Setting title="Built-in MTP" description="Accelerate generation using the model’s own MTP weights.">
              <Switch label="Built-in MTP" checked={!!effectiveProfile.draft?.embedded}
                onChange={() => setBuiltInMtp(!effectiveProfile.draft?.embedded)} />
            </Setting>
            <Button variant="ghost" small onClick={chooseExternalDraft}>Use an external draft</Button>
          </> : <>
            <Field label="Acceleration" help={accelerationMode === "auto" ? accelerationRecommendation : undefined}>
              <AuxiliaryModeSelect id="acceleration-mode" label="Acceleration" mode={accelerationMode} canAuto={!!automaticDraft}
                autoDescription={accelerationRecommendation} onChange={changeAccelerationMode} />
            </Field>
            {embeddedMtp && <Button variant="ghost" small onClick={() => setBuiltInMtp(true)}>Use built-in MTP</Button>}
          </>}
          {accelerationMode === "manual" && showExternalDraft && (
            <>
              <Field label="Draft method">
                <Select
                  id="draft-method"
                  value={manualDraft.specType}
                  onChange={(event) => editDraft({ specType: event.target.value as DraftProfile["specType"], modelPath: "", embedded: false })}
                >
                  <option value="draft-simple">Draft model</option>
                  <option value="draft-mtp">MTP (separate file)</option>
                  <option value="draft-dflash">DFlash</option>
                  <option value="draft-eagle3">EAGLE3</option>
                  <option value="draft-dspark">DSpark</option>
                </Select>
              </Field>
              <AuxiliaryFilePicker id="draft-gguf" label="Draft GGUF" path={manualDraft.modelPath}
                help={manualDraft.specType === "draft-simple" ? "Choose a smaller language model with a compatible vocabulary."
                  : "Choose the matching draft published for this model."} files={scannedDrafts} choosing={choosing === "draft"}
                onChange={(modelPath) => editDraft({ modelPath })} onBrowse={() => void chooseFile("draft")} />
              <div className="two-col-fields">
                <Field label="Draft tokens">
                  <input
                    id="draft-tokens"
                    className="text-input"
                    type="number"
                    min={1}
                    max={128}
                    value={manualDraft.draftMax}
                    onChange={(event) => editDraft({ draftMax: Number(event.target.value) })}
                  />
                </Field>
                <Field label="Draft sampling">
                  <Select
                    id="draft-sampling"
                    value={manualDraft.sampling}
                    onChange={(event) => editDraft({ sampling: event.target.value as DraftProfile["sampling"] })}
                  >
                    <option value="greedy">Greedy</option>
                    <option value="probabilistic">Probabilistic</option>
                  </Select>
                </Field>
                <Field label="Draft GPU layers">
                  <GpuLayersSelect
                    id="draft-gpu-layers"
                    value={manualDraft.gpuLayers ?? ""}
                    inherit="auto"
                    inheritLabel="Runtime default (Auto)"
                    onChange={(value) => editDraft({ gpuLayers: value || null })}
                  />
                </Field>
                <Field label="Draft device">
                  <DeviceSelect
                    id="draft-device"
                    configurationKey={JSON.stringify([settings.runnerPath, settings.vulkanMemoryWorkaround, settings.cudaLargerLaunchQueues])}
                    value={manualDraft.device ?? ""}
                    identities={manualDraft.deviceIdentities}
                    inherit={draft.device || settings.device}
                    inheritIdentities={draft.device ? draft.deviceIdentities : settings.deviceIdentities}
                    onChange={(value, identities) => editDraft({ device: value || null, deviceIdentities: identities })}
                  />
                </Field>
              </div>
            </>
          )}
        </div>
      )}
      {tab === "lora" && <div className="profile-auxiliary-fields">
        <Setting title="LoRA adapter" description="Apply an adapter trained for this model to change how this profile responds.">
          <Switch label="LoRA adapter" checked={!!draft.lora}
            onChange={() => set("lora", draft.lora ? null : { modelPath: "", scale: 1 })} />
        </Setting>
        {draft.lora && <>
          <AuxiliaryFilePicker id="lora-gguf" label="Adapter GGUF" path={draft.lora.modelPath} files={adapters} choosing={choosing === "lora"}
            onChange={(modelPath) => setDraft((current) => ({ ...current, lora: current.lora ? { ...current.lora, modelPath } : null }))}
            onBrowse={() => void chooseFile("lora")} />
          <Field label="Strength" help="1 applies the adapter at its published strength.">
            <input id="lora-scale" className="text-input" type="number" min={-10} max={10} step="any" value={draft.lora.scale}
              onChange={(event) => setDraft((current) => ({ ...current, lora: current.lora ? { ...current.lora, scale: Number(event.target.value) } : null }))} />
          </Field>
        </>}
      </div>}
    </Modal>
  );
}

function BadgeLine({
  label,
  available,
}: {
  label: string;
  available: boolean | null;
}) {
  return (
    <div>
      <span>{label}</span>
      <strong>
        {available == null
          ? "Unknown"
          : available
            ? "Detected"
            : "Not declared"}
      </strong>
    </div>
  );
}
function SamplingControl({
  label,
  value,
  modelDefault,
  modelDefaultMode,
  min,
  max,
  step,
  sliderMin = min,
  sliderMax = max,
  low,
  high,
  help,
  onChange,
}: {
  label: string;
  value: number | null;
  modelDefault?: number | null;
  modelDefaultMode: boolean;
  min: number;
  max: number;
  step: number;
  sliderMin?: number;
  sliderMax?: number;
  low: string;
  high: string;
  help: string;
  onChange: (value: number | null) => void;
}) {
  const id = label.toLowerCase().replaceAll(" ", "-");
  const shownValue = modelDefaultMode
    ? (modelDefault ?? null)
    : (value ?? modelDefault ?? null);
  const [displayValue, setDisplayValue] = useState(
    shownValue == null ? "" : String(shownValue),
  );
  useEffect(
    () => setDisplayValue(shownValue == null ? "" : String(shownValue)),
    [shownValue, modelDefaultMode, value],
  );
  const lockedReason =
    "Model default is enabled. Turn it off to edit sampling fallbacks.";
  const unknownReason =
    "No default is stored in this GGUF. Enter a numeric fallback to use the slider.";
  const slider = (
    <input
      id={`${id}-slider`}
      aria-label={`${label} slider`}
      aria-valuetext={
        shownValue == null ? "Unknown: no default stored in GGUF" : undefined
      }
      className={shownValue == null ? "is-unknown" : ""}
      type="range"
      disabled={modelDefaultMode || shownValue == null}
      min={sliderMin}
      max={sliderMax}
      step={step}
      value={
        shownValue == null
          ? sliderMin
          : Math.min(sliderMax, Math.max(sliderMin, shownValue))
      }
      onChange={(event) => onChange(Number(event.target.value))}
    />
  );
  const numeric = (
    <input
      className="text-input sampling-value"
      type="number"
      aria-label={`${label} fallback`}
      min={min}
      max={max}
      step={step}
      disabled={modelDefaultMode}
      value={displayValue}
      placeholder={modelDefaultMode ? "Unknown" : "Default"}
      onChange={(event) => {
        setDisplayValue(event.target.value);
        if (event.target.value !== "") onChange(Number(event.target.value));
      }}
      onBlur={() => {
        if (displayValue === "") onChange(null);
      }}
    />
  );
  return (
    <section
      className={`sampling-control ${!modelDefaultMode && value != null ? "is-custom" : ""} ${modelDefaultMode ? "is-inherited" : ""}`}
    >
      <div className="sampling-control-heading">
        <div>
          <h3>{label}</h3>
          <p>
            {modelDefault == null
              ? "GGUF default not stored · engine fallback"
              : `GGUF default · ${modelDefault}`}
            {!modelDefaultMode && value == null && modelDefault != null
              ? " · inherited"
              : ""}
          </p>
        </div>
      </div>
      <div className="sampling-control-inputs">
        <div className="sampling-range">
          {modelDefaultMode || shownValue == null ? (
            <ControlHint
              reason={modelDefaultMode ? lockedReason : unknownReason}
            >
              {slider}
            </ControlHint>
          ) : (
            slider
          )}
          <div className="sampling-range-labels">
            <span>{low}</span>
            <span>{high}</span>
          </div>
        </div>
        {modelDefaultMode ? (
          <ControlHint reason={lockedReason}>{numeric}</ControlHint>
        ) : (
          numeric
        )}
      </div>
      <p className="sampling-control-help">{help}</p>
    </section>
  );
}
