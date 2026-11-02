import { useEffect, useRef, useState, type ReactNode } from "react";
import type { AgentMessage, AgentSession, AgentToolCall, ActiveWork } from "./lib/agent";
import { agentIsWorking, humanTool } from "./lib/agent";
import {
  finalTurnMessage,
  formatWorkDuration,
  groupChatTurns,
  type ChatTurn,
} from "./lib/chatTurns";
import { ChatMarkdown, containMessageSelection } from "./ChatMarkdown";
import { Disclosure } from "./Disclosure";
import { Icon, type IconName } from "./icons";
import { Button } from "./ui";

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
  const turns = groupChatTurns(session.messages);
  const currentFailure = ["error", "interrupted"].includes(session.status) ? session.lastError : null;
  const sendFailure = failure || session.sendError;
  const baseline = useRef({id: session.id, messages: new Map(session.messages.map(message => [message.id, {content: !!message.content, reasoning: !!message.reasoning}]))});
  if (baseline.current.id !== session.id)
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
            workingLabel={workingLabel}
            activeWork={latest ? activeWork : null}
            failure={(latest ? currentFailure : null) || turn.user?.turnError}
            onCopy={onCopy}
            baseline={baseline.current.messages}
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
function Turn({
  turn,
  status,
  workingLabel,
  activeWork,
  failure,
  onCopy,
  children,
  baseline,
}: {
  turn: ChatTurn;
  status: string;
  workingLabel: string;
  activeWork?: ActiveWork | null;
  failure?: string | null;
  onCopy: (text: string) => void;
  children?: ReactNode;
  baseline: ReadonlyMap<string, {content: boolean; reasoning: boolean}>;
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
    (message) => message !== final || !!message.reasoning
  );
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
  let steps: {id: string; node: ReactNode; title: string; category: string; categoryKey: string; unconfirmed?: boolean; working: boolean}[] = [];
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
    const summary = closed ? [...categories.values()].map(category => `${category.label}${category.unconfirmed ? " · No confirmed result" : ""}`).join(", ") : current.title;
    flow.push(<Disclosure key={`group:${batch[0].id}`} className="agent-work-detail agent-work-group"
      shimmer={!closed && batch.some(step => step.working)}
      summary={<><Icon name="layers" /><span className="agent-work-group-title">{summary}</span></>}>
      <div className="agent-work-group-items">{batch.map(step => step.node)}</div>
    </Disclosure>);
  };
  for (const message of turn.messages) {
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
        node: <Disclosure key={message.id} className="agent-work-detail" summary={<><Icon name="terminal" /><span>{humanTool(message.toolName || "Tool result")}</span></>}><pre>{message.content}</pre></Disclosure>});
      continue;
    }
    if (message.reasoning) {
      const working = reasoningWorking && message === liveMessage;
      const label = working ? "Reasoning" : "Reasoned";
      const preview = reasoningSummary(message.reasoning);
      steps.push({id: `${message.id}:reasoning`, title: `${label} · ${preview}`, category: "Reasoned", categoryKey: "reasoning", working,
        node: <Disclosure key={`${message.id}:reasoning`} className="agent-reasoning agent-work-detail" shimmer={working}
          summary={<span className="agent-reasoning-summary"><span className="agent-reasoning-title">{label}</span><span className="agent-reasoning-preview"> · {preview}</span></span>}>
          <ChatMarkdown text={message.reasoning} onCopy={onCopy} streaming={working} animateInitial={!baseline.get(message.id)?.reasoning} />
        </Disclosure>});
    }
    if (message.content.trim()) {
      flushSteps(true);
      if (message !== final) flow.push(<article key={`${message.id}:content`} className="agent-message assistant agent-commentary" onMouseDown={containMessageSelection}>
        <ChatMarkdown text={message.content} onCopy={onCopy} streaming={message === liveMessage} animateInitial={!baseline.get(message.id)?.content} />
      </article>);
    }
    for (const call of message.toolCalls || []) {
      const result = results.get(call.id);
      const presentation = toolPresentation(call, result, active);
      steps.push({id: call.id, title: presentation.label, category: toolCategory(call.name), categoryKey: call.name, unconfirmed: !result, working: !result && call.id === workingCallId,
        node: <ToolStep key={call.id} call={call} result={result} presentation={presentation} working={call.id === workingCallId} />});
    }
  }
  flushSteps(!active);
  return (
    <div className={`agent-turn${final ? "" : " has-no-final"}`}>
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
      {status === "cancelled" ? (
        <TurnError neutral text="Conversazione interrotta dall'utente" />
      ) : failure && <TurnError text={failure} />}
    </div>
  );
}
function CompactionStep({message, active, onCopy}: {message: AgentMessage; active: boolean; onCopy: (text: string) => void}) {
  const running = message.compactionStatus === "running" && active;
  const failed = message.compactionStatus === "failed";
  const label = failed ? "Compaction failed" : message.compactionStatus === "cancelled" ? "Compaction stopped" : message.compactionStatus === "running" ? "Compacting conversation" : "Conversation compacted";
  return <Disclosure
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
}: {
  call: AgentToolCall;
  result?: AgentMessage;
  presentation: ReturnType<typeof toolPresentation>;
  working: boolean;
}) {
  const {icons, error, label} = presentation;
  return (
    <Disclosure
      className={`agent-work-detail agent-tool-step${error ? " is-error" : ""}`}
      shimmer={!result && working}
      summary={
        <>
          <Icon name={icons[call.name] || "bolt"} />
          <span className="agent-tool-summary">
            {label}
          </span>
          {!result && working && <i className="agent-pulse" />}
        </>
      }
    >
      <div className="agent-tool-detail">
        <span>Arguments</span>
        <pre>{pretty(call.arguments)}</pre>
        {result && (
          <>
            <span>Result</span>
            <pre>{pretty(result.content)}</pre>
          </>
        )}
      </div>
    </Disclosure>
  );
}
function toolPresentation(call: AgentToolCall, result: AgentMessage | undefined, active: boolean) {
  let args: Record<string, unknown> = {};
  try {
    const value = JSON.parse(call.arguments);
    if (value && typeof value === "object") args = value;
  } catch {
    /* Tool arguments can still be streaming. */
  }
  let error = false;
  if (result) {
    try {
      const value = JSON.parse(result.content);
      error =
        !!value?.error ||
        (call.name === "shell" &&
          typeof value?.exitCode === "number" &&
          value.exitCode !== 0);
    } catch {
      /* Plain tool output. */
    }
  }
  const icons: Record<string, IconName> = {
    read_file: "file",
    write_file: "file",
    edit_file: "file",
    list_files: "folder",
    search_files: "search",
    shell: "terminal",
    search_web: "search",
    fetch_url: "globe",
    load_skill: "bolt",
  };
  const verbs: Record<string, [string, string]> = {
    read_file: ["Read", "Reading"],
    write_file: ["Wrote", "Writing"],
    edit_file: ["Edited", "Editing"],
    list_files: ["Listed files in", "Listing files in"],
    search_files: ["Searched for", "Searching for"],
    shell: ["Ran", "Running"],
    search_web: ["Searched the web for", "Searching the web for"],
    fetch_url: ["Opened", "Opening"],
    load_skill: ["Loaded skill", "Loading skill"],
  };
  const detail = [
    args.command,
    args.path,
    args.query,
    args.pattern,
    args.url,
    args.id,
  ].find((value) => typeof value === "string") as string | undefined;
  const verb = error
    ? `${humanTool(call.name)} failed`
    : verbs[call.name]?.[result ? 0 : 1] || humanTool(call.name);
  const label = `${!result && !active ? `${humanTool(call.name)} · No confirmed result` : verb}${detail ? ` ${detail.replace(/\s+/g, " ")}` : ""}`;
  return {icons, error, label};
}
function toolCategory(name: string): string {
  return ({shell: "Ran commands", read_file: "Read files", write_file: "Wrote files", edit_file: "Edited files", list_files: "Listed files", search_files: "Searched files", search_web: "Searched the web", fetch_url: "Opened pages", load_skill: "Loaded skills"} as Record<string, string>)[name] || humanTool(name);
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
      onMouseDown={containMessageSelection}
    >
      {message.content && (
        <ChatMarkdown text={message.content} onCopy={onCopy} />
      )}
      {message.content && (
        <div className="agent-message-actions">
          <Button
            small
            icon="copy"
            ariaLabel={
              message.role === "user" ? "Copy your message" : "Copy response"
            }
            title="Copy message"
            onClick={() => onCopy(message.content)}
          />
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
      )}
    </article>
  );
}
