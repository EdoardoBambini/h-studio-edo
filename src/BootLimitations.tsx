import { useEffect, useState } from "react";
import { api } from "./lib/bridge";
import type { BootDiagnostics } from "./lib/types";
import { Button } from "./ui";
import { Icon } from "./icons";
import "./boot-limitations.css";

/** These findings describe this machine, including when boot mode is still off. */
export function BootLimitations({native, revision, onNotify, onRepairStartup, repairBlockedReason}: {native: boolean; revision: string; onRepairStartup: () => Promise<unknown>; repairBlockedReason?: string; onNotify: (text: string, error?: boolean) => void}) {
  const [diagnostics, setDiagnostics] = useState<BootDiagnostics | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  useEffect(() => {
    if (!native) return;
    let active = true;
    let pending = false;
    const refresh = async () => {
      if (pending || document.hidden) return;
      pending = true;
      try { const value = await api.bootDiagnostics(); if (active) setDiagnostics(value); }
      catch { /* A temporary read failure must not imply that boot storage is safe. */ }
      finally { pending = false; }
    };
    void refresh();
    const timer = window.setInterval(() => void refresh(), 15000);
    const focus = () => void refresh();
    window.addEventListener("focus", focus);
    return () => { active = false; clearInterval(timer); window.removeEventListener("focus", focus); };
  }, [native, revision]);
  if (!diagnostics?.issues.length) return null;
  return <div className="boot-limitations" aria-label="Before-login availability">
    {diagnostics.issues.map(issue => <div key={issue.id} className={`surface-inset boot-limitation${issue.blocksNow ? " is-blocking" : ""}`}>
      <Icon name={issue.blocksNow ? "alert" : "info"}/>
      <div><h4>{issue.title}</h4><p>{issue.message}</p>
        {issue.resourcePath && !issue.message.includes(issue.resourcePath) && <code>{issue.resourcePath}</code>}
        {issue.action && <Button small busy={busy === issue.id} disabled={busy !== null || (issue.action?.kind === "repair" && !!repairBlockedReason)} disabledReason={issue.action?.kind === "repair" ? repairBlockedReason : undefined} onClick={() => {
          setBusy(issue.id);
          void (issue.action?.kind === "repair" ? onRepairStartup() : api.resolveBootIssue(issue.id)).then(async () => setDiagnostics(await api.bootDiagnostics())).catch(error => onNotify(error instanceof Error ? error.message : String(error), true)).finally(() => setBusy(null));
        }}>{issue.action.label}</Button>}
        {issue.guideUrl && issue.guideUrl !== issue.action?.url && <a href={issue.guideUrl} target="_blank" rel="noopener noreferrer">Read setup guide</a>}
      </div>
    </div>)}
  </div>;
}
