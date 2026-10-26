import { useState } from "react";
import { api } from "./lib/bridge";
import type { ModelProfile, ScannedModel, Settings } from "./lib/types";
import { Button, Field, Modal, Notice, Switch, Setting, Select } from "./ui";
export function newProfile(model: ScannedModel): ModelProfile {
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
    draft: null,
    flashAttention: null,
    fit: null,
  };
}
export function ProfileEditor({
  profile,
  settings,
  library,
  busy,
  onSave,
  onDelete,
  onClose,
}: {
  profile: ModelProfile;
  settings: Settings;
  library: ScannedModel[];
  busy: boolean;
  onSave: (profile: ModelProfile) => void;
  onDelete?: () => void;
  onClose: () => void;
}) {
  const [draft, setDraft] = useState<ModelProfile>(structuredClone(profile));
  const [tab, setTab] = useState("profile");
  const [error, setError] = useState("");
  const [choosing, setChoosing] = useState(false);
  const set = <K extends keyof ModelProfile>(key: K, value: ModelProfile[K]) =>
    setDraft((p) => ({ ...p, [key]: value }));
  const chooseDraft = async () => {
    setChoosing(true);
    try {
      const path = await api.chooseGgufFile();
      if (path)
        setDraft((p) => ({
          ...p,
          draft: p.draft ? { ...p.draft, modelPath: path } : null,
        }));
    } catch (e) {
      setError(String(e));
    } finally {
      setChoosing(false);
    }
  };
  const save = () => {
    if (!/^[A-Za-z0-9_.-]{1,160}$/.test(draft.apiAlias.trim())) {
      setError(
        "Use a unique alias of 1–160 ASCII letters, digits, dots, underscores or hyphens.",
      );
      return;
    }
    if (draft.draft && !draft.draft.modelPath) {
      setError("Choose a draft GGUF file.");
      setTab("draft");
      return;
    }
    setError("");
    onSave({
      ...draft,
      apiAlias: draft.apiAlias.trim(),
      name: draft.name.trim() || draft.apiAlias,
    });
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
                disabled={busy}
                disabledReason="A profile is being saved."
                onClick={onDelete}
              >
                Delete profile
              </Button>
            )}
          </div>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" busy={busy} onClick={save}>
            Save profile
          </Button>
        </>
      }
    >
      <div className="tabs">
        {[
          ["profile", "Profile"],
          ["reasoning", "Reasoning"],
          ["sampling", "Sampling"],
          ["gpu", "GPU"],
          ["draft", "Draft model"],
        ].map(([key, label]) => (
          <button
            key={key}
            className={`tab ${tab === key ? "active" : ""}`}
            onClick={() => setTab(key)}
          >
            {label}
          </button>
        ))}
      </div>
      {error && <Notice tone="warning">{error}</Notice>}
      {tab === "profile" && (
        <>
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
          {numeric(
            "contextSize",
            "Context window",
            `Leave empty to use the global ${settings.contextSize.toLocaleString()} token allocation.`,
            512,
            2097152,
          )}
          <Setting
            title="Expose through API"
            description="The runner loads this profile when a client requests its alias."
          >
            <Switch
              label="Expose through API"
              checked={draft.enabled}
              onChange={() => set("enabled", !draft.enabled)}
            />
          </Setting>
          <p className="form-help" style={{ marginTop: 15 }}>
            Different profiles can use the same GGUF file with separate aliases,
            context allocations and draft settings.
          </p>
        </>
      )}
      {tab === "reasoning" && (
        <>
          <Field
            label="Reasoning mode"
            help="Auto follows the model template. On and Off request an explicit mode."
          >
            <Select
              id="reasoning-mode"
              value={draft.reasoning}
              onChange={(e) =>
                set("reasoning", e.target.value as ModelProfile["reasoning"])
              }
            >
              <option value="auto">Auto</option>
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
            help="Use a value supported by the selected model, for example low, medium or high."
          >
            <input
              id="reasoning-effort"
              className="text-input"
              value={draft.reasoningEffort ?? ""}
              placeholder="Runtime default"
              onChange={(e) => set("reasoningEffort", e.target.value || null)}
            />
          </Field>
        </>
      )}
      {tab === "sampling" && (
        <>
          <div className="two-col-fields">
            {numeric(
              "temperature",
              "Temperature",
              "Leave empty for the runtime default.",
              0,
              5,
              0.05,
            )}
            {numeric(
              "topP",
              "Top P",
              "Nucleus sampling probability.",
              0,
              1,
              0.01,
            )}
            {numeric(
              "topK",
              "Top K",
              "Maximum candidate tokens; 0 disables this limit.",
              0,
              100000,
            )}
            {numeric(
              "minP",
              "Min P",
              "Minimum relative token probability.",
              0,
              1,
              0.01,
            )}
            {numeric(
              "repeatPenalty",
              "Repeat penalty",
              "Leave empty for the runtime default.",
              0,
              10,
              0.01,
            )}
          </div>
          <p className="form-help">
            These are server defaults. A client may send its own generation
            parameters.
          </p>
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
              help="Off preserves the requested allocation. On allows the runtime to fit available memory."
            >
              <Select
                id="memory-fitting"
                value={draft.fit ?? ""}
                onChange={(e) =>
                  set("fit", (e.target.value as ModelProfile["fit"]) || null)
                }
              >
                <option value="">Inherit default</option>
                <option value="on">On</option>
                <option value="off">Off</option>
              </Select>
            </Field>
          </div>
          <Field
            label="GPU layers"
            help={`Leave empty to inherit “${settings.gpuLayers}”. Use all, auto or a non-negative number.`}
          >
            <input
              id="gpu-layers"
              className="text-input"
              value={draft.gpuLayers ?? ""}
              placeholder="Inherit default"
              onChange={(e) => set("gpuLayers", e.target.value || null)}
            />
          </Field>
          <Field
            label="Device"
            help={`Leave empty to inherit ${settings.device || "automatic device selection"}.`}
          >
            <input
              id="device"
              className="text-input"
              value={draft.device ?? ""}
              placeholder="Inherit default"
              onChange={(e) => set("device", e.target.value || null)}
            />
          </Field>
        </>
      )}
      {tab === "draft" && (
        <>
          <Setting
            title="Speculative decoding"
            description="Pair this target with a compatible draft model. The draft is not exposed as a standalone API model."
          >
            <Switch
              label="Speculative decoding"
              checked={!!draft.draft}
              onChange={() =>
                set(
                  "draft",
                  draft.draft
                    ? null
                    : {
                        modelPath: "",
                        specType: "draft-dflash",
                        draftMax: 4,
                        gpuLayers: null,
                        device: null,
                        sampling: "greedy",
                      },
                )
              }
            />
          </Setting>
          {draft.draft && (
            <div style={{ marginTop: 18 }}>
              <Field label="Draft method">
                <Select
                  id="draft-method"
                  value={draft.draft.specType}
                  onChange={(e) =>
                    set("draft", {
                      ...draft.draft!,
                      specType: e.target.value as
                        | "draft-dflash"
                        | "draft-simple",
                    })
                  }
                >
                  <option value="draft-dflash">DFlash</option>
                  <option value="draft-simple">Draft model</option>
                </Select>
              </Field>
              <Field
                label="Draft GGUF"
                help="DFlash requires a drafter trained for this exact target model family."
              >
                <div className="form-row">
                  <input
                    id="draft-gguf"
                    className="text-input"
                    value={draft.draft.modelPath}
                    placeholder="Choose a matching GGUF file"
                    onChange={(e) =>
                      set("draft", {
                        ...draft.draft!,
                        modelPath: e.target.value,
                      })
                    }
                  />
                  <Button
                    icon="folder"
                    busy={choosing}
                    onClick={() => void chooseDraft()}
                  >
                    Browse
                  </Button>
                </div>
              </Field>
              {library.filter((m) => m.isAuxiliary).length > 0 && (
                <Field label="From scanned files">
                  <Select
                    id="from-scanned-files"
                    value={
                      library.some((m) => m.path === draft.draft?.modelPath)
                        ? draft.draft.modelPath
                        : ""
                    }
                    onChange={(e) => {
                      if (e.target.value)
                        set("draft", {
                          ...draft.draft!,
                          modelPath: e.target.value,
                        });
                    }}
                  >
                    <option value="">Select a draft file…</option>
                    {library
                      .filter((m) => m.isAuxiliary)
                      .map((m) => (
                        <option key={m.path} value={m.path}>
                          {m.name}
                        </option>
                      ))}
                  </Select>
                </Field>
              )}
              <div className="two-col-fields">
                <Field label="Draft tokens">
                  <input
                    id="draft-tokens"
                    className="text-input"
                    type="number"
                    min={1}
                    max={128}
                    value={draft.draft.draftMax}
                    onChange={(e) =>
                      set("draft", {
                        ...draft.draft!,
                        draftMax: Number(e.target.value),
                      })
                    }
                  />
                </Field>
                <Field label="Draft sampling">
                  <Select
                    id="draft-sampling"
                    value={draft.draft.sampling}
                    onChange={(e) =>
                      set("draft", {
                        ...draft.draft!,
                        sampling: e.target.value as "greedy" | "probabilistic",
                      })
                    }
                  >
                    <option value="greedy">Greedy</option>
                    <option value="probabilistic">Probabilistic</option>
                  </Select>
                </Field>
                <Field label="Draft GPU layers">
                  <input
                    id="draft-gpu-layers"
                    className="text-input"
                    value={draft.draft.gpuLayers ?? ""}
                    placeholder="Inherit default"
                    onChange={(e) =>
                      set("draft", {
                        ...draft.draft!,
                        gpuLayers: e.target.value || null,
                      })
                    }
                  />
                </Field>
                <Field label="Draft device">
                  <input
                    id="draft-device"
                    className="text-input"
                    value={draft.draft.device ?? ""}
                    placeholder="Inherit default"
                    onChange={(e) =>
                      set("draft", {
                        ...draft.draft!,
                        device: e.target.value || null,
                      })
                    }
                  />
                </Field>
              </div>
            </div>
          )}
        </>
      )}
    </Modal>
  );
}
