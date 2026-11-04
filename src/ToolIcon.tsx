import { useState } from "react";
import { Icon } from "./icons";
import type { AgentToolCall } from "./lib/agent";
import { workflowToolIcon } from "./lib/toolPresentation";

export function ToolIcon({call, snapshots}: {call: AgentToolCall; snapshots?: Record<string, string>}) {
  const icon = workflowToolIcon(call, snapshots);
  const [failed, setFailed] = useState<string | undefined>();
  return icon.src && failed !== icon.src ? <img className="agent-tool-icon" src={icon.src} alt="" aria-hidden="true" onError={() => setFailed(icon.src)}/> : <Icon name={icon.name}/>;
}
