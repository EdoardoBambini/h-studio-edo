import type {ConnectionSetupStatus} from "./lib/types";
import {Button} from "./ui";
import "./tailscale-setup.css";

export function tailscaleSetupState(setup: ConnectionSetupStatus | null, beforeLogin: boolean, busy = false, pending = false) {
  const connected = setup?.tailscaleState === "Running" && !!setup.tailscaleIp;
  const startupReady = !beforeLogin || setup?.tailscaleBeforeLogin !== false;
  const ready = connected && startupReady;
  const login = setup?.tailscaleState === "NeedsLogin";
  return {
    ready,
    label: !setup ? "Checking Tailscale…" : busy ? "Setting up Tailscale…" : pending
      ? !setup.tailscaleInstalled ? "Waiting for installation…" : "Waiting for sign-in…"
      : ready ? `Connected · ${setup.tailscaleIp}` : "Tailscale",
    description: connected && !startupReady
      ? "Enable access before login to keep this computer reachable without a desktop session."
      : !setup?.tailscaleInstalled
        ? "Install Tailscale to securely connect to this computer from another network."
        : login ? "Sign in to Tailscale to securely connect to this computer from another network."
        : "Connect to Tailscale to securely reach this computer from another network.",
    action: connected && !startupReady ? "Enable access before login" : !setup?.tailscaleInstalled
      ? "Install and connect Tailscale" : login ? "Sign in to Tailscale" : "Connect Tailscale",
  };
}

export function TailscaleSetup({setup, beforeLogin, busy = false, pending = false, disabled = false, onSetup}: {
  setup: ConnectionSetupStatus | null;
  beforeLogin: boolean;
  busy?: boolean;
  pending?: boolean;
  disabled?: boolean;
  onSetup: () => void;
}) {
  const state = tailscaleSetupState(setup, beforeLogin, busy, pending);
  return <section className="surface-inset tailscale-setup">
    <strong>{state.label}</strong>
    {state.ready ? <p>Also <a href="https://tailscale.com/download" target="_blank" rel="noreferrer">install Tailscale</a> on your <strong>other device</strong>, sign in to the same account and connect.</p>
      : <><p>{setup ? state.description : "Checking the connection on this computer."}</p>
        {setup && <div className="inline-actions"><Button small busy={busy} disabled={disabled || busy} onClick={onSetup}>{state.action}</Button></div>}</>}
  </section>;
}
