import { useEffect, useState } from "react";
import type { AgentEstimate, ChatSettings } from "./lib/agent";
import { api } from "./lib/bridge";
import { toolSelectionState, toggleToolSelection } from "./lib/toolSelection";
import { Disclosure } from "./Disclosure";
import { Icon, type IconName } from "./icons";
import { Field, Panel, Switch, number } from "./ui";
import "./settings-workspace.css";

const FEATURES = [
  { key: "projectFiles", label: "Read files", detail: "List, read, search and attach files on this computer", icon: "folder" },
  { key: "editFiles", label: "Edit files", detail: "Create and edit files using each chat’s selected permissions", icon: "edit" },
  { key: "shell", label: "Terminal", detail: "Run commands using each chat’s selected permissions", icon: "terminal" },
  { key: "internet", label: "Internet", detail: "Search the web and read pages", icon: "globe" },
  { key: "integrations", label: "Plugins", detail: "Use tools from enabled plugins on this computer", icon: "plug" },
  { key: "skills", label: "Skills", detail: "Send a small index; load full instructions only when needed", icon: "layers" },
] as const satisfies readonly {key: keyof ChatSettings; label: string; detail: string; icon: IconName}[];
const FEATURE_KEYS = FEATURES.map(feature => feature.key);

export function ChatPreferences({section, value, onChange, disabled, native, onManage}: {
  section: "instructions" | "tools" | "search";
  value: ChatSettings;
  onChange: (value: ChatSettings) => void;
  disabled: boolean;
  native: boolean;
  onManage: (section: "plugins" | "skills") => void;
}) {
  const [estimate, setEstimate] = useState<AgentEstimate | null>(null);
  const [estimating, setEstimating] = useState(false);
  const fingerprint = JSON.stringify(value);
  useEffect(() => {
    if (!native || section !== "tools") return;
    let active = true;
    setEstimating(true);
    const timer = setTimeout(() => {
      void api.agentDraft().then(draft => api.agentEstimate(null, {...draft, config: {...draft.config, ...value}}))
        .then(result => { if (active) setEstimate(result); }).catch(() => { if (active) setEstimate(null); }).finally(() => { if (active) setEstimating(false); });
    }, 250);
    return () => { active = false; clearTimeout(timer); };
  }, [fingerprint, native, section]);
  if (section === "instructions") return <Panel title="Instructions" icon="file"><div className="panel-body">
    <Field label="System prompt" help="Applies to all chats and models from their next message.">
      <textarea className="text-input settings-chat-prompt" id="global-chat-prompt" aria-label="System prompt" rows={8} value={value.systemPrompt} disabled={disabled} onChange={event => onChange({...value, systemPrompt: event.target.value})}/>
    </Field>
  </div></Panel>;
  if (section === "search") return <Panel title="Web search" icon="globe"><div className="panel-body">
    <Field label="SearXNG HTTPS address (optional)" help="Leave empty to use Exa’s public search service. A custom SearXNG server must support JSON search.">
      <input className="text-input" type="url" id="global-search-address" aria-label="SearXNG HTTPS address (optional)" placeholder="https://search.example.net" value={value.searxngUrl} disabled={disabled} onChange={event => onChange({...value, searxngUrl:event.target.value})}/>
    </Field>
  </div></Panel>;
  return <Panel title="Tools" icon="tools"><div className="panel-body">
    <div className="settings-overhead"><span>Added instructions</span><strong>{estimate ? `${estimate.exact ? "" : "≈"}${number(estimate.totalOverheadTokens)} tokens` : estimating ? "Estimating…" : "—"}</strong></div>
    <Disclosure className="settings-all-tools" summary="All tools" headerActions={<Switch label="All tools" checked={toolSelectionState(value,FEATURE_KEYS) === "all"} indeterminate={toolSelectionState(value,FEATURE_KEYS) === "mixed"} disabled={disabled} onChange={() => onChange({...value,...toggleToolSelection(value,FEATURE_KEYS)})}/>}>
      {FEATURES.map(feature => <div className="setting-row" key={feature.key}>
        <div className="setting-copy"><h3 className="settings-tool-heading"><Icon name={feature.icon}/>{feature.label}<span className="settings-tool-cost">{estimate?.featureTokens?.[feature.key] != null ? `≈${number(estimate.featureTokens[feature.key])} tok` : ""}</span></h3>
          <p>{feature.detail}</p>
          {(feature.key === "skills" || feature.key === "integrations") && <button className="settings-tool-link" type="button" onClick={() => onManage(feature.key === "skills" ? "skills" : "plugins")}>Manage {feature.key === "skills" ? "skills" : "plugins"}</button>}
        </div>
        <Switch label={feature.label} checked={value[feature.key]} disabled={disabled} onChange={() => onChange({...value,[feature.key]:!value[feature.key]})}/>
      </div>)}
    </Disclosure>
    <p className="settings-tools-help">Changes apply to the next turn in every chat. Each conversation keeps its own approval mode. Tool results and skills loaded during a turn add tokens as needed.</p>
    {estimate && <div className="settings-tool-breakdown">
      <div><span>Core instructions</span><strong>{estimate.exact ? "" : "≈"}{number(estimate.coreTokens)}</strong></div>
      <div><span>Tool definitions</span><strong>{estimate.exact ? "" : "≈"}{number(estimate.toolTokens)}</strong></div>
      <div><span>Skill index</span><strong>{estimate.exact ? "" : "≈"}{number(estimate.skillIndexTokens)}</strong></div>
    </div>}
  </div></Panel>;
}
