import { useEffect, useState } from "react";
import { api } from "./lib/bridge";
import type { AgentExternalModel, AgentExternalModelInput } from "./lib/agent";
import { isHStudioModel } from "./lib/agent";
import { Badge, Button, Field, Modal, Notice, Select } from "./ui";
import { Disclosure } from "./Disclosure";
import { Icon } from "./icons";
import { reportFieldError } from "./FieldErrors";

export function AgentModelDialog({
  onClose,
  onSave,
  initial,
  onRemove,
  initialEffort,
}: {
  onClose: () => void;
  onSave: (model: AgentExternalModelInput, effort?: string | null) => Promise<AgentExternalModel>;
  initialEffort?: string | null;
  initial?: AgentExternalModel | null;
  onRemove?: (id: string) => Promise<void>;
}) {
  const [baseUrl, setBaseUrl] = useState(initial?.baseUrl || "");
  const [identityModel, setIdentityModel] = useState(initial);
  useEffect(() => {
    if (!initial) return;
    let active = true;
    void api.agentRefreshExternalModel(initial.id).then(model => { if (active) setIdentityModel(model); }).catch(() => {});
    return () => { active = false; };
  }, [initial?.id]);
  const [apiKey, setApiKey] = useState("");
  const [modelId, setModelId] = useState(initial?.modelId || "");
  const [displayName, setDisplayName] = useState(initial?.displayName || "");
  const [providerName, setProviderName] = useState(initial?.providerName || "");
  const [providerId, setProviderId] = useState(initial?.providerId || "");
  const [context, setContext] = useState(
    initial?.contextTokens ? String(initial.contextTokens) : ""
  );
  const [clearKey, setClearKey] = useState(false);
  const [replaceHeaders, setReplaceHeaders] = useState(!initial);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [headers, setHeaders] = useState<{ name: string; value: string }[]>([]);
  const [busy, setBusy] = useState(false);
  const [effort, setEffort] = useState(initialEffort || "");
  const [error, setError] = useState<string | null>(null);
  const metadataSummary = initial?.metadata ? [
    initial.metadata.architecture,
    initial.metadata.quantization,
    initial.metadata.capabilities?.toolCalls === true ? "Tool calls supported" : initial.metadata.capabilities?.toolCalls === false ? "Tool calls not supported" : null,
    initial.metadata.capabilities?.reasoning === true ? "Reasoning supported" : initial.metadata.capabilities?.reasoning === false ? "Reasoning not supported" : null,
  ].filter(Boolean).join(" · ") : "";
  const save = async () => {
    if (busy) return;
    setError(null);
    setBusy(true);
    let field = "external-base-url";
    try {
      const url = new URL(baseUrl.trim());
      if (!["http:", "https:"].includes(url.protocol))
        throw Error("Use an http:// or https:// API URL.");
      const name = providerName.trim() || url.hostname;
      const id =
        providerId.trim() ||
        name
          .toLowerCase()
          .replace(/[^a-z0-9_-]+/g, "-")
          .replace(/^-|-$/g, "") ||
        "provider";
      const customHeaders: Record<string, string> = {};
      for (const [index, header] of headers.entries()) {
        field = !header.name.trim() ? `external-header-${index}-name` : `external-header-${index}-value`;
        if (!header.name.trim() && !header.value.trim()) continue;
        if (!header.name.trim() || !header.value.trim())
          throw Error("Enter both a header name and value.");
        if (
          Object.keys(customHeaders).some(
            (key) => key.toLowerCase() === header.name.trim().toLowerCase()
          )
        )
          throw Error("Header names must be unique.");
        customHeaders[header.name.trim()] = header.value;
      }
      field = "external-context";
      const contextTokens = context.trim() ? Number(context) : null;
      if (
        contextTokens !== null &&
        (!Number.isSafeInteger(contextTokens) ||
          contextTokens < 1024 ||
          contextTokens > 16777216)
      )
        throw Error(
          "Context tokens must be a whole number between 1,024 and 16,777,216."
        );
      field = "external-base-url";
      await onSave({
        id: initial?.id,
        providerId: id,
        providerName: name,
        baseUrl: url.href,
        apiKey: clearKey ? "" : apiKey || undefined,
        modelId: modelId.trim(),
        displayName: displayName.trim() || modelId.trim(),
        contextTokens,
        headers: replaceHeaders ? customHeaders : undefined,
        reasoningEffortLevels: initial?.reasoningEffortLevels,
      }, effort || null);
      setApiKey("");
      setHeaders([]);
      onClose();
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      const fields: [string, string][] = [["provider id", "external-provider-id"], ["provider name", "external-provider-name"], ["model display name", "external-display-name"], ["model id", "external-model-id"], ["context", "external-context"]];
      reportFieldError(fields.find(([name]) => message.toLowerCase().includes(name))?.[1] || field, message);
    } finally {
      setBusy(false);
    }
  };
  if (confirmRemove && initial && onRemove)
    return (
      <Modal
        title="Delete model?"
        description="Chats using this model keep their history. Select another model to continue them."
        onClose={() => {
          if (!busy) setConfirmRemove(false);
        }}
        footer={
          <>
            <Button disabled={busy} onClick={() => setConfirmRemove(false)}>
              Cancel
            </Button>
            <Button
              variant="danger"
              busy={busy}
              disabled={busy}
              onClick={async () => {
                setBusy(true);
                setError(null);
                try {
                  await onRemove(initial.id);
                  onClose();
                } catch (error) {
                  setError(
                    error instanceof Error ? error.message : String(error)
                  );
                } finally {
                  setBusy(false);
                }
              }}
            >
              Delete model
            </Button>
          </>
        }
      >
        <p>{initial.displayName}</p>
        {error && <Notice tone="warning">{error}</Notice>}
      </Modal>
    );
  return (
    <Modal
      title={initial ? "Edit model" : "Add model"}
      description="Connect an OpenAI-compatible API."
      onClose={() => {
        if (!busy) onClose();
      }}
      footer={
        <>
          {initial && onRemove && (
            <Button
              variant="danger"
              disabled={busy}
              onClick={() => setConfirmRemove(true)}
            >
              Delete model
            </Button>
          )}
          <Button disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            busy={busy}
            disabled={busy || !baseUrl.trim() || !modelId.trim()}
            validate onClick={() => void save()}
          >
            {initial ? "Save model" : "Add model"}
          </Button>
        </>
      }
    >
      <div className="agent-model-form">
        {isHStudioModel(identityModel) && baseUrl === initial?.baseUrl && modelId === initial?.modelId && <div className="agent-provider-identity"><Badge tone="success"><Icon name="check" />hStudio verified provider</Badge></div>}
        <Field
          label="Base URL"
          help="For example http://localhost:1234/v1 or your provider’s HTTPS API URL."
        >
          <input
            className="text-input"
            id="external-base-url"
            aria-label="Base URL"
            type="url"
            value={baseUrl}
            disabled={busy}
            autoFocus
            placeholder="https://api.example.com/v1"
            onChange={(event) => setBaseUrl(event.target.value)}
          />
        </Field>
        <Field
          label="API key"
          help={
            clearKey
              ? "The saved key will be removed when you save."
              : initial?.hasApiKey
              ? "Leave empty to keep the saved key."
              : "Optional when the endpoint needs no authentication or uses a custom header."
          }
        >
          <input
            className="text-input"
            aria-label="API key"
            type="password"
            autoComplete="off"
            value={apiKey}
            disabled={busy}
            onChange={(event) => {
              setApiKey(event.target.value);
              if (event.target.value) setClearKey(false);
            }}
          />
          {initial?.hasApiKey && (
            <Button
              small
              disabled={busy}
              onClick={() => {
                setClearKey(!clearKey);
                setApiKey("");
              }}
            >
              {clearKey ? "Keep saved key" : "Remove saved key"}
            </Button>
          )}
        </Field>
        <Field
          label="Model ID"
          help="The exact model identifier used by the provider."
        >
          <input
            className="text-input"
            id="external-model-id"
            aria-label="Model ID"
            value={modelId}
            disabled={busy}
            placeholder="model-name"
            onChange={(event) => setModelId(event.target.value)}
          />
        </Field>
        <Field label="Display name" help="Optional. Defaults to the model ID.">
          <input
            className="text-input"
            id="external-display-name"
            aria-label="Model display name"
            value={displayName}
            disabled={busy}
            onChange={(event) => setDisplayName(event.target.value)}
          />
        </Field>
        {!!initial?.reasoningEffortLevels.length && (
          <Field label="Reasoning" help="Used by this chat from the next message.">
            <Select aria-label="External model reasoning" value={effort} disabled={busy}
              onChange={event => setEffort(event.target.value)}>
              <option value="">Model default</option>
              {initial.reasoningEffortLevels.map(level => <option key={level} value={level}>{level}</option>)}
            </Select>
          </Field>
        )}
        {metadataSummary && <p className="form-help">{metadataSummary}</p>}
        <Disclosure
          summary="Connection options"
          className="agent-model-options"
        >
          <Field
            label="Provider name"
            help="Optional. Defaults to the hostname."
          >
            <input
              className="text-input"
              id="external-provider-name"
              aria-label="Provider name"
              value={providerName}
              disabled={busy}
              onChange={(event) => setProviderName(event.target.value)}
            />
          </Field>
          <Field
            label="Provider ID"
            help="Optional. Generated from the provider name."
          >
            <input
              className="text-input"
              id="external-provider-id"
              aria-label="Provider ID"
              value={providerId}
              disabled={busy}
              onChange={(event) => setProviderId(event.target.value)}
            />
          </Field>
          <Field
            label="Context tokens"
            help="Detected on save when available. Set a value to override the provider’s limit."
          >
            <input
              className="text-input"
              id="external-context"
              aria-label="External context tokens"
              type="number"
              min="1024"
              max="16777216"
              step="1"
              value={context}
              disabled={busy}
              onChange={(event) => setContext(event.target.value)}
            />
          </Field>
          <div className="agent-model-headers">
            <div className="agent-tools-title">
              <h3>Headers</h3>
              <Button
                small
                icon="plus"
                disabled={busy}
                onClick={() => {
                  setReplaceHeaders(true);
                  setHeaders((items) => [...items, { name: "", value: "" }]);
                }}
              >
                {initial && !replaceHeaders && initial.headerNames.length
                  ? "Replace headers"
                  : "Add header"}
              </Button>
            </div>
            {initial && !replaceHeaders && initial.headerNames.length > 0 && (
              <>
                <p className="form-help">
                  Saved headers: {initial.headerNames.join(", ")}. Their values
                  are kept unless replaced.
                </p>
                <Button
                  small
                  disabled={busy}
                  onClick={() => {
                    setReplaceHeaders(true);
                    setHeaders([]);
                  }}
                >
                  Remove saved headers
                </Button>
              </>
            )}
            {initial && replaceHeaders && initial.headerNames.length > 0 && (
              <p className="form-help">
                Saved headers will be replaced when you save.
              </p>
            )}
            {headers.map((header, index) => (
              <div className="agent-model-header" key={index}>
                <input
                  className="text-input"
                  id={`external-header-${index}-name`}
                  aria-label={`Header ${index + 1} name`}
                  value={header.name}
                  placeholder="Header name"
                  disabled={busy}
                  onChange={(event) =>
                    setHeaders((items) =>
                      items.map((item, i) =>
                        i === index
                          ? { ...item, name: event.target.value }
                          : item
                      )
                    )
                  }
                />
                <input
                  className="text-input"
                  id={`external-header-${index}-value`}
                  aria-label={`Header ${index + 1} value`}
                  type="password"
                  autoComplete="off"
                  value={header.value}
                  placeholder="Value"
                  disabled={busy}
                  onChange={(event) =>
                    setHeaders((items) =>
                      items.map((item, i) =>
                        i === index
                          ? { ...item, value: event.target.value }
                          : item
                      )
                    )
                  }
                />
                <Button
                  small
                  icon="close"
                  ariaLabel={`Remove header ${index + 1}`}
                  disabled={busy}
                  onClick={() =>
                    setHeaders((items) => items.filter((_, i) => i !== index))
                  }
                />
              </div>
            ))}
          </div>
        </Disclosure>
      </div>
    </Modal>
  );
}
