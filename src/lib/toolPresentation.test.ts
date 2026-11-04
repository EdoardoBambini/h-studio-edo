import {describe, expect, it} from "vitest";
import {renderToStaticMarkup} from "react-dom/server";
import {createElement} from "react";
import {workflowToolIcon, workflowToolLabel} from "./toolPresentation";
import {toolEventLabel, type AgentToolCall, type AgentSession} from "./agent";
import {ChatTranscript} from "../ChatTranscript";

const key="a".repeat(64),icon="data:image/png;base64,iVBORw0KGgo=";
const call:AgentToolCall={id:"call",name:"load_skill",arguments:JSON.stringify({name:"local:5f9012fd87ac:design-helper",resource:"references/layout.md"}),presentation:{displayName:"Figma",iconKey:key,iconName:"file"}};
describe("workflow presentation",()=>{
  it("preserves ordinary tool failure and unconfirmed labels",()=>{
    const shell={id:"shell",name:"shell",arguments:'{"command":"npm test"}'};
    expect(workflowToolLabel(shell,"failed")).toBe("Shell failed npm test");
    expect(workflowToolLabel(shell,"unconfirmed")).toBe("Shell · No confirmed result npm test");
  });
  it("uses saved names, supporting resource and real icons without exposing opaque IDs",()=>{
    expect(workflowToolLabel(call,"working")).toBe("Loading skill · Figma · references/layout.md");
    expect(workflowToolLabel(call,"completed")).toBe("Loaded skill · Figma · references/layout.md");
    expect(workflowToolIcon(call,{[key]:icon})).toEqual({name:"file",src:icon});
    expect(toolEventLabel(JSON.stringify({...call,arguments:JSON.parse(call.arguments)}))).toContain("Figma");
    expect(workflowToolLabel({...call,presentation:undefined},"working")).toContain("Design helper");
    expect(workflowToolLabel({...call,presentation:undefined},"working")).not.toContain("5f9012fd87ac");
  });
  it("renders a live grouped plugin step with its own icon and preserves the completed identity",()=>{
    const plugin={...call,id:"plugin",name:"call_integration_tool",arguments:JSON.stringify({integrationId:"4e79ee77-cc9b-4d51-af60-ab4ed57e97e7",toolName:"read_document",arguments:{}}),presentation:{displayName:"Design service",iconKey:key,iconName:"plug"}};
    const session={id:"chat",status:"running",usage:{},toolIcons:{[key]:icon},messages:[{id:"u",role:"user",content:"Use the design service"},{id:"a",role:"assistant",content:"",toolCalls:[{id:"read",name:"read_file",arguments:'{"path":"notes.md"}'},plugin]}]} as unknown as AgentSession;
    const live=renderToStaticMarkup(createElement(ChatTranscript,{session,workingLabel:"Working",activeWork:{kind:"tool",callId:"plugin"},onCopy(){}}));
    expect(live).toContain("Using Design service · Read document");expect(live).toContain(`src="${icon}"`);expect(live).not.toContain("Calling integration tool 4e79");
    session.status="idle";session.messages.push({id:"result",role:"tool",toolCallId:"plugin",content:'{"ok":true}'});
    const done=renderToStaticMarkup(createElement(ChatTranscript,{session,workingLabel:"Working",onCopy(){}}));expect(done).toContain("Used Design service · Read document");expect(done).toContain(`src="${icon}"`);
  });
  it("rejects remote and malformed icon data and falls back to normal tool icons",()=>{
    expect(workflowToolIcon(call,{[key]:"https://example.com/tracker.png"})).toEqual({name:"file",src:undefined});
    expect(workflowToolIcon({...call,presentation:{displayName:"Figma",iconKey:key,iconName:"unknown"}},{[key]:"data:image/svg+xml;base64,PHN2Zz4="})).toEqual({name:"file",src:undefined});
    expect(workflowToolLabel({...call,name:"list_integration_tools",presentation:undefined,arguments:'{"integrationId":"4e79ee77-cc9b-4d51-af60-ab4ed57e97e7"}'},"working")).toBe("Finding plugin tools");
  });
});
