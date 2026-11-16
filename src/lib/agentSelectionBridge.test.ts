import {afterEach, describe, expect, it, vi} from "vitest";
import {invoke} from "@tauri-apps/api/core";
import {api, DEFAULT_SETTINGS} from "./bridge";

vi.mock("@tauri-apps/api/core", () => ({invoke:vi.fn(), Channel:class {}}));
afterEach(() => {vi.unstubAllGlobals(); vi.clearAllMocks();});

describe("chat selection RPC identity", () => {
  it("sends the stable configuration identity separately from its current public alias", async () => {
    vi.stubGlobal("window", {__TAURI_INTERNALS__:{}});
    await api.agentCreate("/project", "current-alias", null, "stable-config");
    expect(invoke).toHaveBeenLastCalledWith("agent_create", {
      projectDirectory:"/project", profileAlias:"current-alias", externalModelId:null, profileId:"stable-config",
    });
    await api.agentConfigure("chat", "new-alias", {...DEFAULT_SETTINGS.chat, permissionMode:"ask", reasoningEffort:null}, undefined, null, "stable-config");
    expect(invoke).toHaveBeenLastCalledWith("agent_configure", expect.objectContaining({
      id:"chat", profileAlias:"new-alias", externalModelId:null, profileId:"stable-config",
    }));
  });

  it("keeps existing external-model callers free of a local configuration identity", async () => {
    vi.stubGlobal("window", {__TAURI_INTERNALS__:{}});
    await api.agentCreate("", "", "external-model");
    expect(invoke).toHaveBeenLastCalledWith("agent_create", {
      projectDirectory:"", profileAlias:"", externalModelId:"external-model", profileId:null,
    });
  });
});

describe("owner-side model configuration merges", () => {
  it("distinguishes general saves and a single configuration edit without changing legacy bulk calls", async () => {
    vi.stubGlobal("window", {__TAURI_INTERNALS__:{}});
    await api.saveSettings(DEFAULT_SETTINGS, {preserveModelConfigurations:true});
    expect(invoke).toHaveBeenLastCalledWith("save_settings", {settings:DEFAULT_SETTINGS, preserveModelConfigurations:true});
    await api.saveSettings(DEFAULT_SETTINGS, {configurationId:"edited-config"});
    expect(invoke).toHaveBeenLastCalledWith("save_settings", {settings:DEFAULT_SETTINGS, configurationId:"edited-config"});
    await api.saveSettings(DEFAULT_SETTINGS);
    expect(invoke).toHaveBeenLastCalledWith("save_settings", {settings:DEFAULT_SETTINGS});
  });
});
