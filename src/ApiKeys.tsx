import { useEffect, useId, useState } from "react";
import { api } from "./lib/bridge";
import type { IssuedApiKey, NetworkApiKey } from "./lib/types";
import { Button, Modal } from "./ui";

export function ApiKeys({
  native,
  scope,
  embedded = false,
  onCopy,
  onError,
}: {
  native: boolean;
  scope: "lan" | "https";
  embedded?: boolean;
  onCopy: (value: string) => void;
  onError?: (message: string) => void;
}) {
  const keyNameId = useId();
  const [keys, setKeys] = useState<NetworkApiKey[]>([]);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [issued, setIssued] = useState<IssuedApiKey | null>(null);
  const [confirm, setConfirm] = useState<{
    key: NetworkApiKey;
    action: "rotate" | "delete";
  } | null>(null);
  const refresh = () => api.listApiKeys(scope).then(setKeys);
  useEffect(() => {
    if (native) void refresh().catch((error) => onError?.(String(error)));
  }, [native, scope]);
  const perform = async (work: () => Promise<void>) => {
    setBusy(true);
    try {
      await work();
      await refresh();
    } catch (error) {
      onError?.(String(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className={`connection-keys ${embedded ? "embedded" : ""}`}>
      {!embedded && <h3>API keys</h3>}
      <div className="connection-key-create">
        <div className="form-field">
          <label htmlFor={keyNameId}>Key name</label>
          <input
            id={keyNameId}
            className="text-input"
            aria-label="API key name"
            placeholder="Key name, e.g. MacBook OpenCode"
            value={name}
            maxLength={80}
            onChange={(e) => setName(e.target.value)}
          />
        </div>
        <Button
          small
          icon="plus"
          disabled={!native || busy || !name.trim()}
          onClick={() =>
            void perform(async () => {
              setIssued(await api.issueApiKey(scope, name));
              setName("");
            })
          }
        >
          Create key
        </Button>
      </div>
      <p className="form-help">
        Use a separate key for each harness. Copy a new key before closing its
        dialog.
      </p>
      {keys.map((key) => (
        <div className="connection-key-row" key={key.id}>
          <div>
            <strong>{key.name}</strong>
            <small>
              {key.prefix}… · Created{" "}
              {new Date(key.createdAt).toLocaleDateString()}
              {key.rotatedAt
                ? ` · Rotated ${new Date(key.rotatedAt).toLocaleDateString()}`
                : ""}
            </small>
          </div>
          <Button
            small
            disabled={busy}
            onClick={() => setConfirm({ key, action: "rotate" })}
          >
            Rotate
          </Button>
          <Button
            small
            disabled={busy}
            onClick={() => setConfirm({ key, action: "delete" })}
          >
            Delete
          </Button>
        </div>
      ))}
      {issued && (
        <Modal
          title="Copy your API key"
          onClose={() => setIssued(null)}
          description="This key is shown only now. Store it in your harness before closing."
          footer={<Button onClick={() => setIssued(null)}>Done</Button>}
        >
          <div className="connection-issued-secret">
            <code>{issued.secret}</code>
            <Button small icon="copy" onClick={() => onCopy(issued.secret)}>
              Copy key
            </Button>
          </div>
        </Modal>
      )}
      {confirm && (
        <Modal
          title={
            confirm.action === "rotate"
              ? `Rotate ${confirm.key.name}?`
              : `Delete ${confirm.key.name}?`
          }
          description={
            confirm.action === "rotate"
              ? "Update any harness using this key with the replacement."
              : "Harnesses using this key will lose access."
          }
          onClose={() => !busy && setConfirm(null)}
          footer={
            <>
              <Button disabled={busy} onClick={() => setConfirm(null)}>
                Cancel
              </Button>
              <Button
                busy={busy}
                onClick={() =>
                  void perform(async () => {
                    if (confirm.action === "rotate")
                      setIssued(
                        await api.issueApiKey(
                          scope,
                          confirm.key.name,
                          confirm.key.id,
                        ),
                      );
                    else await api.revokeApiKey(scope, confirm.key.id);
                    setConfirm(null);
                  })
                }
              >
                {confirm.action === "rotate" ? "Rotate key" : "Delete key"}
              </Button>
            </>
          }
        />
      )}
    </section>
  );
}
