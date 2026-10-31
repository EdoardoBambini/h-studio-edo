import {describe, expect, it} from "vitest";
import {tailscaleSetupState} from "./TailscaleSetup";
import type {ConnectionSetupStatus} from "./lib/types";
const status: ConnectionSetupStatus = {platform:"linux", sshInstalled:true, sshListening:true, tailscaleInstalled:false, tailscaleState:"Missing", tailscaleIp:null, tailscaleAuthUrl:null, tailscaleError:null};
describe("shared Tailscale setup", () => {
  it("guides installation, sign-in and connection without describing the other device prematurely", () => {
    expect(tailscaleSetupState(status, false).action).toBe("Install and connect Tailscale");
    expect(tailscaleSetupState({...status, tailscaleInstalled:true, tailscaleState:"NeedsLogin"}, false).description).toMatch(/^Sign in/);
    expect(tailscaleSetupState({...status, tailscaleInstalled:true, tailscaleState:"Stopped"}, false).description).toMatch(/^Connect/);
    expect(tailscaleSetupState(null, false).ready).toBe(false);
  });
  it("requires a running connection and any configured before-login readiness", () => {
    const running = {...status, tailscaleInstalled:true, tailscaleState:"Running", tailscaleIp:"100.80.0.1", tailscaleBeforeLogin:false};
    expect(tailscaleSetupState(running, false).ready).toBe(true);
    expect(tailscaleSetupState(running, true).ready).toBe(false);
    expect(tailscaleSetupState(running, true).action).toBe("Enable access before login");
    expect(tailscaleSetupState({...running, tailscaleBeforeLogin:true}, true).ready).toBe(true);
    expect(tailscaleSetupState({...running, tailscaleIp:null}, false).ready).toBe(false);
  });
});
