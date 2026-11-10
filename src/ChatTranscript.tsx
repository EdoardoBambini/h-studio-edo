import { memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { AgentMessage, AgentSession, AgentToolCall, ActiveWork, ImageGenerationProgress } from "./lib/agent";
import { agentIsWorking, humanTool } from "./lib/agent";
import {
  finalTurnMessage,
  formatWorkDuration,
  groupChatTurns,
  type ChatTurn,
} from "./lib/chatTurns";
import { ChatArtifact, artifactId } from "./ChatArtifact";
import { ChatMarkdown } from "./ChatMarkdown";
import { Disclosure } from "./Disclosure";
import { Icon } from "./icons";
import { Spinner } from "./Spinner";
import { ToolIcon } from "./ToolIcon";
import { workflowToolLabel } from "./lib/toolPresentation";
import { Button } from "./ui";

const LAZY_DETAIL_LENGTH = 2048;

export function ChatTranscript({
  session,
  workingLabel,
  activeWork,
  failure,
  onCopy,
  children,
}: {
  session: AgentSession;
  workingLabel: string;
  activeWork?: ActiveWork | null;
  failure?: string | null;
  onCopy: (text: string) => void;
  children?: ReactNode;
}) {
  const turns = useMemo(() => groupChatTurns(session.messages), [session.messages]);
  const currentFailure = ["error", "interrupted"].includes(session.status) ? session.lastError : null;
  const sendFailure = failure || session.sendError;
  const baseline = useRef<{id: string; messages: ReadonlyMap<string, {content: boolean; reasoning: boolean}>} | null>(null);
  if (baseline.current?.id !== session.id)
    baseline.current = {id: session.id, messages: new Map(session.messages.map(message => [message.id, {content: !!message.content, reasoning: !!message.reasoning}]))};
  return (
    <>
      {turns.map((turn, index) => {
        const latest = index === turns.length - 1;
        const status = latest
          ? session.status
          : turn.user?.turnStatus || "idle";
        return (
          <Turn
            key={turn.id}
            turn={turn}
            status={status}
            workingLabel={latest ? workingLabel : "Working"}
            deferLayout={index < turns.length - 4}
            activeWork={latest ? activeWork : null}
            imageGeneration={latest ? session.imageGeneration : undefined}
            failure={(latest ? currentFailure : null) || turn.user?.turnError}
            onCopy={onCopy}
            baseline={baseline.current!.messages}
            toolIcons={session.toolIcons}
          >
            {latest ? children : null}
          </Turn>
        );
      })}
      {!turns.length && currentFailure && <TurnError text={currentFailure} />}
      {sendFailure && <TurnError text={sendFailure} />}
    </>
  );
}
function attachedResult(message: AgentMessage) {
  if (message.role !== "tool" || message.toolName !== "attach_file") return null;
  try {
    const value = JSON.parse(message.content);
    const id = typeof value?.artifactId === "string" && artifactId(`hstudio-artifact:${value.artifactId}`);
    return id && typeof value.fileName === "string" && typeof value.mimeType === "string"
      ? {id, fileName: value.fileName as string, mimeType: value.mimeType as string,
        sizeBytes: Number.isFinite(value.sizeBytes) ? Number(value.sizeBytes) : undefined}
      : null;
  } catch {
    return null;
  }
}
const Turn = memo(function Turn({
  turn,
  status,
  workingLabel,
  deferLayout,
  activeWork,
  imageGeneration,
  failure,
  onCopy,
  children,
  baseline,
  toolIcons,
}: {
  turn: ChatTurn;
  deferLayout: boolean;
  status: string;
  workingLabel: string;
  activeWork?: ActiveWork | null;
  imageGeneration?: ImageGenerationProgress;
  failure?: string | null;
  onCopy: (text: string) => void;
  children?: ReactNode;
  baseline: ReadonlyMap<string, {content: boolean; reasoning: boolean}>;
  toolIcons?: Record<string, string>;
}) {
  const active = agentIsWorking(status);
  const liveMessage = active ? [...turn.messages].reverse().find(message => message.role === "assistant") : undefined;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!active || !turn.user?.turnStartedAtMs) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [active, turn.user?.turnStartedAtMs]);
  const final = finalTurnMessage(turn, status);
  const attachments = new Map(turn.messages.map(attachedResult).filter(attachment => attachment !== null)
    .map(attachment => [attachment.id, attachment]));
  const elapsed =
    active && turn.user?.turnStartedAtMs != null
      ? now - turn.user.turnStartedAtMs
      : turn.user?.turnDurationMs;
  const label = active
    ? "Working"
    : status === "cancelled"
    ? "Stopped"
    : status === "error"
    ? "Failed"
    : status === "interrupted"
    ? "Work interrupted"
    : "Worked";
  const heading = `${label}${
    elapsed != null
      ? `${
          active || status === "idle" ? " for" : " after"
        } ${formatWorkDuration(elapsed)}`
      : active
      ? "…"
      : ""
  }`;
  const hasWork = turn.messages.some(
    (message) => message.role !== "prompt_read" && (message !== final || !!message.reasoning)
  );
  // Prefill is transient request telemetry, not a completed work step. It can
  // recur after tool calls and must not split reasoning/tool activity groups.
  const promptIndex = turn.messages.map(message => message.role).lastIndexOf("prompt_read");
  const prompt = turn.messages[promptIndex]?.promptProgress;
  const loadingPrompt = status === "running" && prompt?.status === "reading" &&
    !turn.messages.slice(promptIndex + 1).some(message => message.role !== "assistant" ||
      !!message.content.trim() || !!message.reasoning || !!message.toolCalls?.length);
  const results = new Map(
    turn.messages
      .filter((message) => message.role === "tool" && message.toolCallId)
      .map((message) => [message.toolCallId, message])
  );
  const callIds = new Set(
    turn.messages.flatMap(
      (message) => message.toolCalls?.map((call) => call.id) || []
    )
  );
  const pendingCalls = turn.messages.flatMap(message => message.toolCalls || []).filter(call => !results.has(call.id));
  const workingCallId = status === "running" && (!activeWork || activeWork.kind === "tool")
    ? activeWork?.callId || (workingLabel === "Preparing a tool call" ? pendingCalls.at(-1)?.id : pendingCalls[0]?.id)
    : undefined;
  const reasoningWorking = status === "running" && (activeWork?.kind === "reasoning" || (!activeWork && !pendingCalls.length && !!liveMessage?.reasoning && !liveMessage.content));
  const flow: ReactNode[] = [];
  let steps: {id: string; node: ReactNode; title: string; category: string; categoryKey: string; unconfirmed?: boolean; working: boolean; icon?: ReactNode}[] = [];
  const flushSteps = (closed: boolean) => {
    if (!steps.length) return;
    const batch = steps;
    steps = [];
    if (batch.length === 1) { flow.push(batch[0].node); return; }
    const current = batch.find(step => step.working) || batch.find(step => step.id === activeWork?.callId) || batch.find(step => step.id === pendingCalls[0]?.id) || batch.at(-1)!;
    const categories = new Map<string, {label: string; unconfirmed: boolean}>();
    for (const step of batch) {
      const previous = categories.get(step.categoryKey);
      categories.set(step.categoryKey, {label: step.category, unconfirmed: !!step.unconfirmed || !!previous?.unconfirmed});
    }
    const summary = closed ? [...categories.values()].map((category, index) => {
      const label = index === 0 ? category.label : category.label.charAt(0).toLowerCase() + category.label.slice(1);
      return `${label}${category.unconfirmed ? " · No confirmed result" : ""}`;
    }).join(", ") : current.title;
    flow.push(<Disclosure key={`group:${batch[0].id}`} className="agent-work-detail agent-work-group"
      shimmer={!closed && batch.some(step => step.working)}
      summary={<>{!closed && current.icon ? current.icon : <Icon name="layers" />}<span className="agent-work-group-title">{summary}</span></>}>
      <div className="agent-work-group-items">{batch.map(step => step.node)}</div>
    </Disclosure>);
  };
  for (const message of turn.messages) {
    if (message.role === "prompt_read") {
      continue;
    }
    if (message.role === "model_load") {
      flushSteps(true);
      const loading = message.modelLoadStatus === "loading" && active;
      const label = message.modelLoadStatus === "ready" ? `${message.content} ready`
        : message.modelLoadStatus === "failed" ? `Failed to load ${message.content}`
        : !loading ? `Loading ${message.content} interrupted` : `Loading ${message.content}`;
      flow.push(<div key={message.id} className={`agent-model-load-step${loading ? " is-loading" : ""}`} role="status">
        <Icon name={loading ? "memory" : message.modelLoadStatus === "ready" ? "check" : "alert"}/><span>{label}</span>
      </div>);
      continue;
    }
    if (message.role === "compaction") {
      flushSteps(true);
      flow.push(<CompactionStep key={message.id} message={message} active={active} onCopy={onCopy} />);
      continue;
    }
    if (message.role === "tool") {
      if (!callIds.has(message.toolCallId || "")) steps.push({id: message.id, title: humanTool(message.toolName || "Tool result"), category: toolCategory(message.toolName || ""), categoryKey: message.toolName || "tool", working: false,
        node: <Disclosure lazy={message.content.length > LAZY_DETAIL_LENGTH} key={message.id} className="agent-work-detail" summary={<><Icon name="terminal" /><span>{humanTool(message.toolName || "Tool result")}</span></>}><pre>{message.content}</pre></Disclosure>});
      continue;
    }
    if (message.reasoning) {
      const working = reasoningWorking && message === liveMessage;
      const label = working ? "Reasoning" : "Reasoned";
      const preview = reasoningSummary(message.reasoning);
      steps.push({id: `${message.id}:reasoning`, title: `${label} · ${preview}`, category: "Reasoned", categoryKey: "reasoning", working,
        node: <Disclosure lazy={message.reasoning.length > LAZY_DETAIL_LENGTH} key={`${message.id}:reasoning`} className="agent-reasoning agent-work-detail" shimmer={working}
          summary={<span className="agent-reasoning-summary"><span className="agent-reasoning-title">{label}</span><span className="agent-reasoning-preview"> · {preview}</span></span>}>
          <ChatMarkdown text={message.reasoning} onCopy={onCopy} streaming={working} animateInitial={!baseline.get(message.id)?.reasoning} />
        </Disclosure>});
    }
    if (message.content.trim()) {
      flushSteps(true);
      if (message !== final) flow.push(<article key={`${message.id}:content`} className="agent-message assistant agent-commentary">
        <ChatMarkdown text={message.content} onCopy={onCopy} streaming={message === liveMessage} animateInitial={!baseline.get(message.id)?.content} />
      </article>);
    }
    for (const call of message.toolCalls || []) {
      const result = results.get(call.id);
      const presentation = toolPresentation(call, result, active);
      steps.push({id: call.id, title: presentation.label, category: toolCategory(call.name), categoryKey: call.name, unconfirmed: !result, working: !result && call.id === workingCallId, icon: <ToolIcon call={call} snapshots={toolIcons}/>,
        node: <ToolStep key={call.id} call={call} result={result} presentation={presentation} working={call.id === workingCallId} toolIcons={toolIcons} />});
    }
  }
  flushSteps(!active);
  if (loadingPrompt) {
    const percent = prompt.total > 0 ? Math.min(100, Math.floor(100 * prompt.processed / prompt.total)) : null;
    flow.push(<div key="prompt-loading" className="agent-model-load-step agent-prompt-loading is-loading" role="status">
      <Spinner/><span>Loading{percent === null ? "" : ` ${percent}%`}</span>
    </div>);
  }
  return (
    <div className={`agent-turn${final ? "" : " has-no-final"}${deferLayout ? " agent-turn-offscreen" : ""}`}>
      {turn.user && <Message message={turn.user} onCopy={onCopy} />}
      {(active || hasWork || elapsed != null) && (
        <Disclosure
          className="agent-turn-work"
          shimmer={status === "running"}
          open={active || (status !== "idle" && status !== "cancelled")}
          summary={
            <>
              <span>{heading}</span>
              {active && (
                <span className="agent-turn-live">
                  <i className="agent-pulse" />
                  {workingLabel !== "Working" ? workingLabel : null}
                </span>
              )}
            </>
          }
        >
          <div className="agent-work-flow">
            {flow}
          </div>
        </Disclosure>
      )}
      {children}
      {active && imageGeneration && (
        <div className="agent-turn-final has-work">
          <ImageGenerationPreview progress={imageGeneration} />
        </div>
      )}
      {final && (
        <div
          className={
            hasWork || elapsed != null
              ? "agent-turn-final has-work"
              : "agent-turn-final"
          }
        >
          <Message message={final} onCopy={onCopy} />
        </div>
      )}
      {attachments.size > 0 && <div className="agent-message-attachments">
        {[...attachments.values()].map(attachment => <ChatArtifact key={attachment.id} {...attachment} />)}
      </div>}
      {status === "cancelled" ? (
        <TurnError neutral text="Conversazione interrotta dall'utente" />
      ) : failure && <TurnError text={failure} />}
    </div>
  );
}, (previous, next) => {
  const {turn: before, toolIcons: beforeIcons, ...previousProps} = previous;
  const {turn: after, toolIcons: afterIcons, ...nextProps} = next;
  return Object.keys(previousProps).every(key => {
    const prop = key as keyof typeof previousProps;
    return previousProps[prop] === nextProps[prop];
  }) && before.user === after.user
    && before.messages.length === after.messages.length
    && before.messages.every((message, index) => message === after.messages[index])
    && (beforeIcons === afterIcons || (
      Object.keys(beforeIcons || {}).length === Object.keys(afterIcons || {}).length
      && Object.entries(beforeIcons || {}).every(([id, icon]) => afterIcons?.[id] === icon)
    ));
});
function ImageGenerationPreview({progress}: {progress: ImageGenerationProgress}) {
  const {width, height, percent, previewPng} = progress;
  const displayWidth = Math.min(width, 700, 700 * width / height);
  const phase = percent === 0 ? "Preparing image" : percent === 100 ? "Finalizing image" : null;
  return <div
    className={`chat-image-generation${previewPng ? " has-preview" : ""}`}
    style={{width: displayWidth, aspectRatio: `${width} / ${height}`}}
    role="progressbar" aria-label="Generating image" aria-valuenow={percent}
    aria-valuetext={phase ? `${phase} · ${percent}%` : undefined}
  >
    {previewPng && <img src={`data:image/png;base64,${previewPng}`} alt="" />}
    <span>{percent}%{phase && <small>{phase}</small>}</span>
  </div>;
}
function CompactionStep({message, active, onCopy}: {message: AgentMessage; active: boolean; onCopy: (text: string) => void}) {
  const running = message.compactionStatus === "running" && active;
  const failed = message.compactionStatus === "failed";
  const label = failed ? "Compaction failed" : message.compactionStatus === "cancelled" ? "Compaction stopped" : message.compactionStatus === "running" ? "Compacting conversation" : "Conversation compacted";
  return <Disclosure
    lazy={message.content.length > LAZY_DETAIL_LENGTH}
    className={`agent-work-detail agent-compaction${failed ? " is-error" : ""}`}
    shimmer={running}
    open={failed}
    summary={<><Icon name={failed ? "alert" : "layers"} /><span>{label}{running ? " · This could take a few minutes" : ""}</span></>}
  >
    {failed ? <p>{message.content}</p> : <ChatMarkdown text={message.content} onCopy={onCopy} />}
  </Disclosure>;
}
function TurnError({text, neutral = false}: {text: string; neutral?: boolean}) {
  return <div className={`agent-turn-error${neutral ? " is-neutral" : ""}`} role={neutral ? "status" : "alert"}>
    <Icon name={neutral ? "stop" : "alert"} />
    <div>{text}</div>
  </div>;
}
function ToolStep({
  call,
  result,
  presentation,
  working,
  toolIcons,
}: {
  call: AgentToolCall;
  result?: AgentMessage;
  presentation: ReturnType<typeof toolPresentation>;
  working: boolean;
  toolIcons?: Record<string, string>;
}) {
  const {error, label} = presentation;
  return (
    <Disclosure
      lazy={call.arguments.length + (result?.content.length || 0) > LAZY_DETAIL_LENGTH}
      className={`agent-work-detail agent-tool-step${error ? " is-error" : ""}`}
      shimmer={!result && working}
      summary={
        <>
          <ToolIcon call={call} snapshots={toolIcons}/>
          <span className="agent-tool-summary">
            {label}
          </span>
          {!result && working && <i className="agent-pulse" />}
        </>
      }
    >
      <ToolDetails argumentsText={call.arguments} resultText={result?.content} />
    </Disclosure>
  );
}
function ToolDetails({argumentsText, resultText}: {argumentsText: string; resultText?: string}) {
  return <div className="agent-tool-detail">
    <span>Arguments</span>
    <pre>{pretty(argumentsText)}</pre>
    {resultText !== undefined && <>
      <span>Result</span>
      <pre>{pretty(resultText)}</pre>
    </>}
  </div>;
}
function toolPresentation(call: AgentToolCall, result: AgentMessage | undefined, active: boolean) {
  let error = false;
  if (result) {
    try {
      const value = JSON.parse(result.content);
      error =
        !!value?.error || value?.isError === true ||
        (call.name === "shell" &&
          typeof value?.exitCode === "number" &&
          value.exitCode !== 0);
    } catch {
      /* Plain tool output. */
    }
  }
  return {error, label: workflowToolLabel(call, error ? "failed" : result ? "completed" : active ? "working" : "unconfirmed")};
}

function toolCategory(name: string): string {
  if (name === "attach_file") return "Attached files";
  return ({shell: "Ran commands", read_file: "Read files", write_file: "Wrote files", edit_file: "Edited files", list_files: "Listed files", search_files: "Searched files", search_web: "Searched the web", fetch_url: "Opened pages", load_skill: "Loaded skills", search_skills: "Found skills", import_skill: "Imported skills", install_skill: "Installed skills", search_skill_marketplace: "Searched skill marketplaces", generate_image: "Generated images", search_integrations: "Found plugins", list_integration_tools: "Found plugin tools", call_integration_tool: "Used plugins", request_integration_setup: "Requested plugin setup"} as Record<string, string>)[name] || humanTool(name);
}
function reasoningSummary(text: string): string {
  return (
    text
      .replace(/```[^\n]*\n?/g, " ")
      .replace(/!?(?:\[([^\]]+)\])\([^)]*\)/g, "$1")
      .replace(/^[\s#>*_`~-]+/, "")
      .replace(/[*_`]/g, "")
      .replace(/\s+/g, " ")
      .trim() || "…"
  );
}
function pretty(value: string): string {
  try {
    return JSON.stringify(JSON.parse(value), null, 2);
  } catch {
    return value;
  }
}
function Message({
  message,
  onCopy,
}: {
  message: AgentMessage;
  onCopy: (text: string) => void;
}) {
  const sentAt =
    message.createdAtMs ??
    (message.role === "user" ? message.turnStartedAtMs : undefined);
  const date = sentAt != null ? new Date(sentAt) : null;
  const validDate = date && Number.isFinite(date.getTime()) ? date : null;
  return (
    <article
      className={`agent-message ${message.role}`}
    >
      {message.content && (
        <ChatMarkdown text={message.content} onCopy={onCopy} />
      )}
      {!!message.attachments?.length && <div className="agent-message-attachments">
        {message.attachments.map(attachment => <ChatArtifact key={attachment.id} {...attachment} />)}
      </div>}
      {(message.content || message.attachments?.length) ? (
        <div className="agent-message-actions">
          {message.content && <Button
            small
            icon="copy"
            ariaLabel={
              message.role === "user" ? "Copy your message" : "Copy response"
            }
            title="Copy message"
            onClick={() => onCopy(message.content)}
          />}
          {validDate && (
            <time
              className="agent-message-time"
              dateTime={validDate.toISOString()}
              title={validDate.toLocaleString(undefined, {
                dateStyle: "full",
                timeStyle: "long",
              })}
            >
              {validDate.toLocaleString(undefined, {
                dateStyle: "medium",
                timeStyle: "short",
              })}
            </time>
          )}
        </div>
      ) : null}
    </article>
  );
}
