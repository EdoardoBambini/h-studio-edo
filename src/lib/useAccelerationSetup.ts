import {useCallback, useEffect, useRef, useState} from "react";
import {api} from "./bridge";
import {accelerationBusy, shouldPromptAcceleration, type AccelerationStatus} from "./acceleration";

const failureMessage = (failure: unknown) => failure instanceof Error ? failure.message : String(failure);

/** Component downloads belong to the desktop GUI, independently of provider
 * ownership. Preference writes never replace a pending Settings draft. */
export function useAccelerationSetup({enabled, canPrompt, onError}: {
  enabled: boolean; canPrompt: boolean; onError: (message: string) => void;
}) {
  const [status, setStatus] = useState<AccelerationStatus | null>(null);
  const [dontAskAgain, setDontAskAgain] = useState<boolean | null>(null);
  const [promptOpen, setPromptOpen] = useState(false);
  const offered = useRef(false);
  const live = useRef(false);
  const request = useRef(0);
  const reading = useRef<Promise<AccelerationStatus> | null>(null);
  const acting = useRef(false);
  const activity = useRef(status); activity.current = status;
  const onErrorRef = useRef(onError); onErrorRef.current = onError;
  const reportedFailure = useRef("");
  const refresh = useCallback(async () => {
    if (!enabled || acting.current) return;
    const version = ++request.current;
    const pending = reading.current || api.accelerationStatus();
    reading.current = pending;
    try {
      const next = await pending;
      if (live.current && version === request.current) setStatus(next);
    } catch { /* A background check never interrupts startup or model work. */ }
    finally { if (reading.current === pending) reading.current = null; }
  }, [enabled]);
  useEffect(() => {
    if (!enabled) return;
    live.current = true;
    let active = true;
    void api.accelerationPromptDismissed().then(value => {
      if (active) setDontAskAgain(value);
    }).catch(() => { if (active) setDontAskAgain(true); });
    void refresh();
    let last = Date.now();
    const timer = window.setInterval(() => {
      const interval = accelerationBusy(activity.current) ? 800 : 30000;
      if (Date.now() - last >= interval) {last = Date.now(); void refresh();}
    }, 800);
    window.addEventListener("focus", refresh);
    return () => {
      active = false; live.current = false; ++request.current;
      clearInterval(timer); window.removeEventListener("focus", refresh);
    };
  }, [enabled, refresh]);
  useEffect(() => {
    if (!enabled || !canPrompt || dontAskAgain === null || offered.current || !shouldPromptAcceleration(status, dontAskAgain)) return;
    const open = () => {
      if (offered.current || document.querySelector('[role="dialog"]') || document.visibilityState === "hidden") return;
      offered.current = true; setPromptOpen(true);
    };
    open();
    const timer = window.setInterval(open, 1000);
    return () => clearInterval(timer);
  }, [enabled, canPrompt, dontAskAgain, status]);
  useEffect(() => {
    if (status?.phase === "error" && status.message) {
      const key = `${status.candidate?.id}:${status.message}`;
      if (reportedFailure.current !== key) {
        reportedFailure.current = key; onErrorRef.current(status.message);
      }
    } else if (accelerationBusy(status)) reportedFailure.current = "";
  }, [status]);
  const install = async () => {
    if (!status?.candidate || acting.current) return;
    acting.current = true; reading.current = null;
    const version = ++request.current;
    try {
      const next = await api.startAccelerationSetup(status.candidate.id);
      if (live.current && version === request.current) setStatus(next);
    } finally { acting.current = false; }
  };
  const cancel = async () => {
    if (acting.current) return;
    acting.current = true; reading.current = null;
    const version = ++request.current;
    try {
      const next = await api.cancelAccelerationSetup();
      if (live.current && version === request.current) setStatus(next);
    } finally { acting.current = false; }
  };
  const changePreference = async (dismissed: boolean) => {
    const saved = await api.setAccelerationPromptDismissed(dismissed);
    if (live.current) setDontAskAgain(saved);
  };
  return {status, promptOpen, dontAskAgain: dontAskAgain === true, refresh,
    install, cancel, changePreference, onError: (failure: string) => onErrorRef.current(failureMessage(failure)),
    closePrompt: () => {offered.current = true; setPromptOpen(false);}};
}
