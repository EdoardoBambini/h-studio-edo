import appIcon from "../assets/icon.svg";
import { Button, Notice } from "./ui";
import type { ServiceSetupPhase } from "./lib/serviceSetup";

export function RunnerSetup({
  phase,
  installed,
  supported,
  reason,
  error,
  busy,
  checking,
  onInstall,
  onRetry,
}: {
  phase: Exclude<ServiceSetupPhase, "ready">;
  installed: boolean;
  supported: boolean;
  reason?: string | null;
  error?: string | null;
  busy: boolean;
  checking: boolean;
  onInstall: () => void;
  onRetry: () => void;
}) {
  const checkingStatus = phase === "checking";
  return (
    <main className="service-setup" aria-busy={busy || checking}>
      <div className="service-setup-brand">
        <img src={appIcon} alt="" />
        <span>Llama Deck</span>
      </div>
      <section
        className="service-setup-card"
        aria-labelledby="service-setup-title"
      >
        <div className="service-setup-symbol" aria-hidden="true">
          {checkingStatus ? (
            <span className="spinner" />
          ) : (
            <img src={appIcon} alt="" />
          )}
        </div>
        <h1 id="service-setup-title">
          {checkingStatus
            ? "Checking the runner"
            : phase === "error"
              ? "Unable to check the runner"
              : installed
                ? "Finish runner setup"
                : "Set up your runner"}
        </h1>
        <p className="service-setup-description">
          {checkingStatus
            ? "Checking whether the runner service is ready on this computer."
            : phase === "error"
              ? "Llama Deck needs to check its runner service before you can continue. Try again to verify its status."
              : "The runner service runs your models and makes them available to connected apps. Install it once, then start and stop the runner from Llama Deck."}
        </p>
        {error && <Notice tone="warning">{error}</Notice>}
        {phase === "install" && !supported && (
          <Notice tone="warning">
            {reason || "The runner service is unavailable on this computer."}
          </Notice>
        )}
        {phase === "install" && supported && (
          <>
            <Button
              variant="primary"
              icon="download"
              busy={busy}
              onClick={onInstall}
            >
              {busy
                ? "Installing service…"
                : installed
                  ? "Finish setup"
                  : "Install runner service"}
            </Button>
            <p className="service-setup-footnote">
              Your system may ask you to approve installation. Installation does
              not start the runner or enable startup before login.
            </p>
          </>
        )}
        {(phase === "error" || (phase === "install" && !supported)) && (
          <Button icon="refresh" busy={checking} onClick={onRetry}>
            Check again
          </Button>
        )}
        {busy && (
          <p className="service-setup-progress" role="status">
            Complete any approval request from your system to continue.
          </p>
        )}
      </section>
    </main>
  );
}
