import type { AgentToolCall } from "./agent";
import type { IconName } from "../icons";

type Phase = "working" | "completed" | "failed" | "unconfirmed";
export function toolArguments(call: Pick<AgentToolCall, "arguments">): Record<string, unknown> {
  try { const value: unknown = JSON.parse(call.arguments); return value && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {}; }
  catch { return {}; }
}
const text = (value: unknown) => typeof value === "string" ? value.replace(/\s+/g, " ").trim() : "";
const readable = (value: string) => value.replace(/[_-]+/g, " ").replace(/^./, letter => letter.toUpperCase());
const skillFallback = (value: unknown) => {
  const name = text(value).replace(/^builtin:/, "").replace(/^local:[a-f\d]+:/i, "");
  return /^[a-z][a-z\d_-]{0,99}$/i.test(name) ? readable(name) : "";
};
export function workflowToolLabel(call: AgentToolCall, phase: Phase): string {
  const args = toolArguments(call);
  const target = text(call.presentation?.displayName);
  const complete = phase === "completed";
  let label: string;
  switch (call.name) {
    case "search_project_chats": label = `${complete ? "Searched" : "Searching"} project chats${text(args.query) ? ` · ${text(args.query)}` : ""}`; break;
    case "load_skill": {
      const name = target || skillFallback(args.name);
      const resource = text(args.resource);
      label = `${complete ? "Loaded" : "Loading"} skill${name ? ` · ${name}` : ""}${resource && resource !== "SKILL.md" ? ` · ${resource}` : ""}`;
      break;
    }
    case "list_integration_tools": label = `${complete ? "Found" : "Finding"} ${target ? `${target} tools` : "plugin tools"}`; break;
    case "call_integration_tool": {
      const operation = readable(text(args.toolName));
      label = `${complete ? "Used" : "Using"} ${target || "plugin"}${operation ? ` · ${operation}` : ""}`;
      break;
    }
    case "request_integration_setup": label = `${complete ? "Reviewed" : "Waiting for"} ${target ? `${target} setup` : "plugin setup"}`; break;
    case "install_skill": label = `${complete ? "Installed" : "Installing"} skill${target ? ` · ${target}` : ""}`; break;
    case "import_skill": label = `${complete ? "Imported" : "Importing"} skill`; break;
    case "search_skill_marketplace": label = `${complete ? "Searched" : "Searching"} skill marketplaces${text(args.query) ? ` · ${text(args.query)}` : ""}`; break;
    case "attach_file": label = complete ? "Attached file" : "Attaching file"; break;
    case "generate_image": label = complete ? "Generated image" : "Generating image"; break;
    default: {
      const verbs: Record<string, [string, string]> = {read_file:["Read","Reading"],write_file:["Wrote","Writing"],edit_file:["Edited","Editing"],list_files:["Listed files in","Listing files in"],search_files:["Searched for","Searching for"],shell:["Ran","Running"],search_web:["Searched the web for","Searching the web for"],fetch_url:["Opened","Opening"],search_skills:["Found skills for","Finding skills for"],search_integrations:["Found plugins for","Finding plugins for"]};
      const verb = verbs[call.name]?.[complete ? 0 : 1] || readable(call.name);
      const detail = [args.command,args.path,args.query,args.pattern,args.url,args.id].map(text).find(Boolean);
      if (phase === "failed") return `${readable(call.name)} failed${detail ? ` ${detail}` : ""}`;
      if (phase === "unconfirmed") return `${readable(call.name)} · No confirmed result${detail ? ` ${detail}` : ""}`;
      label = `${verb}${detail ? ` ${detail}` : ""}`;
    }
  }
  return phase === "failed" ? `${label.replace(/^(?:Loading|Finding|Using|Waiting for|Installing|Importing|Searching|Generating)/, "").trim()} · Failed`
    : phase === "unconfirmed" ? `${label} · No confirmed result` : label;
}
const icons: Record<string, IconName> = {read_file:"file",write_file:"file",edit_file:"file",list_files:"folder",search_files:"search",search_project_chats:"search",shell:"terminal",search_web:"search",fetch_url:"globe",load_skill:"file",search_skills:"file",search_skill_marketplace:"search",install_skill:"download",import_skill:"file",generate_image:"image",attach_file:"file",search_integrations:"plug",list_integration_tools:"plug",call_integration_tool:"plug",request_integration_setup:"plug"};
const presentationIcons = new Set<IconName>(["file","plug","compose","download","check","help","image"]);
export function workflowToolIcon(call: AgentToolCall, snapshots?: Record<string, string>): {name: IconName; src?: string} {
  const proposed = call.presentation?.iconName as IconName | undefined;
  const name = proposed && presentationIcons.has(proposed) ? proposed : icons[call.name] || "tools";
  const key = call.presentation?.iconKey;
  const source = key && /^[a-f\d]{64}$/.test(key) ? snapshots?.[key] : undefined;
  const src = source && source.length <= 350_050 && /^data:image\/(?:png|jpeg|webp|gif);base64,[a-z\d+/=]+$/i.test(source) ? source : undefined;
  return {name, src};
}
