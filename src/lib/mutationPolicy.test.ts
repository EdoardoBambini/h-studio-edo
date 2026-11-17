import { imageConfigurationChangeReason } from "./mutationPolicy";
import { describe, expect, it } from "vitest";
import type { AppSnapshot, ModelProfile } from "./types";
import { inferenceDefaultReason, memoryFitUpdateReason, modelDeletionReason, profileMutationReason, profileUpdateReason, profilesUsingModel, runtimeConfigurationLocked, runtimeDraftReason } from "./mutationPolicy";
import type { RuntimeDeviceReport } from "./runtimeDevices";
import { DEFAULT_SETTINGS } from "./bridge";

const profile = (id: string, modelPath = `/${id}.gguf`, enabled = true): ModelProfile => ({
  id, apiAlias: id, name: id, modelPath, enabled, contextSize: null, reasoning: "auto",
  reasoningBudget: null, reasoningEffort: null, temperature: null, topP: null,
  topK: null, minP: null, repeatPenalty: null, gpuLayers: null, device: null,
  draft: null, flashAttention: null, fit: null,
});
const engine = (overrides: Partial<NonNullable<AppSnapshot["runner"]["mutation"]>> = {}): AppSnapshot["runner"] => ({
  state: "ready", active: true, pid: 42, endpoint: "http://127.0.0.1:8082/v1",
  version: null, latencyMs: null, error: null, runtimePath: null,
  mutation: { busyAliases: [], transitioningAliases: [], activeRequests: 0, catalogUpdating: false, unknownActivity: false, ...overrides },
});
const devices: RuntimeDeviceReport = {devices: [
  {id:"Vulkan0",name:"Dedicated GPU",backend:"vulkan",vendor:"amd",memoryKind:"dedicated",totalMemoryMib:24576},
  {id:"MTL0",name:"Unified GPU",backend:"metal",vendor:"apple",memoryKind:"unified",totalMemoryMib:16384},
],warning:null,recommended:{backend:"vulkan",deviceIds:["Vulkan0"]}};

describe("model mutation policy", () => {
  it("protects local-only configurations while permitting unrelated and new variants", () => {
    const runner = engine({busyAliases: ["a"], activeRequests: 1});
    expect(profileMutationReason(undefined, runner)).toBeUndefined();
    expect(profileMutationReason(profile("a", "/a.gguf", false), runner)).toMatch(/processing a request/);
    expect(profileMutationReason(profile("b"), runner)).toBeUndefined();
    expect(profileMutationReason(profile("a"), runner)).toMatch(/processing a request/);
  });

  it("permits edits of an idle loaded model but protects loading and unloading aliases", () => {
    expect(profileMutationReason(profile("a"), engine())).toBeUndefined();
    expect(profileMutationReason(profile("a"), engine({transitioningAliases: ["a"]}))).toMatch(/loading or unloading/);
    expect(profileMutationReason(profile("b"), engine({transitioningAliases: ["a"]}))).toBeUndefined();
  });

  it("permits display-name and API-visibility edits during inference but protects runtime edits", () => {
    const saved = profile("a");
    const runner = engine({busyAliases: ["a"], activeRequests: 1});
    expect(profileUpdateReason(saved, {...saved, name: "New display name"}, runner)).toBeUndefined();
    expect(profileUpdateReason(saved, {...saved}, {...runner, mutation: undefined})).toBeUndefined();
    expect(profileUpdateReason(saved, {...saved, apiAlias: "new-alias"}, runner)).toMatch(/processing a request/);
    expect(profileUpdateReason(saved, {...saved, enabled: false}, runner)).toBeUndefined();
    expect(profileUpdateReason(saved, {...saved, contextSize: 4096}, runner)).toMatch(/processing a request/);
    expect(profileUpdateReason(saved, {...saved, projectorPath: "/vision.gguf"}, runner)).toMatch(/processing a request/);
    expect(profileUpdateReason(saved, {...saved, lora: {modelPath: "/lora.gguf", scale: 1}}, runner)).toMatch(/processing a request/);
    expect(profileUpdateReason(saved, {...saved, projectorPath: null, lora: null, accelerationMode: "off"}, runner)).toBeUndefined();
    expect(profileUpdateReason({...saved, enabled: false}, {...saved, contextSize: 4096}, runner)).toMatch(/processing a request/);
    expect(profileUpdateReason(saved, {...saved, contextSize: 4096}, engine())).toBeUndefined();
  });

  it("does not infer safe activity from absent telemetry", () => {
    expect(profileMutationReason(profile("a"), {...engine(), mutation: undefined})).toMatch(/checked/);
    expect(profileMutationReason(profile("a"), {...engine(), ownerConnected: false, pid: null})).toMatch(/connection is restored/);
    expect(profileMutationReason(profile("a"), engine({unknownActivity: true}))).toMatch(/checked/);
    expect(profileMutationReason(profile("a", "/a.gguf", false), engine({unknownActivity: true}))).toMatch(/checked/);
    expect(profileMutationReason(profile("a"), {...engine(), pid: null})).toBeUndefined();
  });

  it("explains confirmed boot-owner failure without changing mutation permissions", () => {
    const saved = profile("a");
    const runner = {...engine(), state: "stopped", active: false, ownerConnected: false, pid: null};
    const reason = "Provider before login could not start. Open Settings → Desktop startup to repair it.";
    expect(profileMutationReason(saved, runner, reason)).toBe(reason);
    expect(profileMutationReason(undefined, runner, reason)).toBeUndefined();
    expect(profileMutationReason({...saved, enabled: false}, runner, reason)).toBe(reason);
    expect(profileUpdateReason(saved, {...saved, name: "Display name"}, runner, reason)).toBeUndefined();
    expect(profileUpdateReason(saved, {...saved, contextSize: 4096}, runner, reason)).toBe(reason);
    expect(inferenceDefaultReason("contextSize", [saved], runner, reason)).toBe(reason);
    expect(runtimeDraftReason({...DEFAULT_SETTINGS, modelProfiles: [saved]}, {...DEFAULT_SETTINGS, modelProfiles: [saved], contextSize: 4096}, runner, false, reason)).toBe(reason);
    expect(modelDeletionReason({path: saved.modelPath}, [saved], runner, reason)).toBe(reason);
    expect(modelDeletionReason({path: "/unrelated.gguf"}, [saved], runner, reason)).toBeUndefined();
    // A reconnected owner resumes the existing idle/busy rules, not the stale warning.
    expect(profileMutationReason(saved, {...runner, ownerConnected: true}, reason)).toBeUndefined();
    expect(profileMutationReason(saved, {...engine({busyAliases: ["a"]}), ownerConnected: true}, reason)).toMatch(/processing a request/);
  });

  it("keeps unrelated files deletable and protects primary, draft and split-shard references", () => {
    const a = profile("a", "/models/main-00001-of-00003.gguf");
    const b = {...profile("b"), lora: {modelPath: "/models/lora.gguf", scale: 1}, draft: {modelPath: "/models/aux.gguf", specType: "draft-simple" as const, draftMax: 5, gpuLayers: null, device: null, sampling: "greedy" as const}};
    const runner = engine({busyAliases: ["a", "b"], activeRequests: 2});
    expect(modelDeletionReason({path: "/models/unrelated.gguf"}, [a, b], runner)).toBeUndefined();
    expect(modelDeletionReason({path: "/models/main-00002-of-00003.gguf"}, [a, b], runner)).toMatch(/a is processing/);
    expect(modelDeletionReason({path: "/models/aux.gguf"}, [a, b], runner)).toMatch(/b is processing/);
    expect(modelDeletionReason({path: "/models/lora.gguf"}, [a, b], runner)).toMatch(/b is processing/);
    expect(modelDeletionReason({path: "/models/aux.gguf"}, [{...b, enabled: false}], runner)).toMatch(/b is processing/);
    expect(modelDeletionReason({path: a.modelPath}, [a], engine())).toBeUndefined();
  });

  it("normalizes Windows casing and separators without making POSIX paths case-insensitive", () => {
    expect(profilesUsingModel({path: "C:\\Models\\MODEL.GGUF"}, [profile("a", "c:/models/model.gguf")])).toHaveLength(1);
    expect(profilesUsingModel({path: "/Models/MODEL.GGUF"}, [profile("a", "/models/model.gguf")])).toHaveLength(0);
  });

  it("briefly locks catalog mutations without blocking unrelated file deletion", () => {
    const runner = engine({catalogUpdating: true});
    expect(profileMutationReason(undefined, runner)).toMatch(/catalog is updating/);
    expect(modelDeletionReason({path: "/unrelated.gguf"}, [profile("a")], runner)).toBeUndefined();
  });
});

describe("router process configuration", () => {
  it("allows an empty API but keeps a router locked even when no model is loaded", () => {
    expect(runtimeConfigurationLocked({...engine(), pid: null}, true)).toBe(false);
    expect(runtimeConfigurationLocked(engine(), true)).toBe(true);
    expect(runtimeConfigurationLocked({...engine(), state: "loading"}, true)).toBe(true);
    expect(runtimeConfigurationLocked({...engine(), state: "stopped", pid: null}, false)).toBe(false);
    expect(runtimeConfigurationLocked({...engine(), state: "error"}, false)).toBe(true);
    expect(runtimeConfigurationLocked({...engine(), pid: null}, true, true)).toBe(true);
    expect(runtimeConfigurationLocked({...engine({catalogUpdating: true}), pid: null}, true)).toBe(true);
    expect(runtimeConfigurationLocked({...engine(), ownerConnected: false, pid: null}, true)).toBe(true);
  });

  it("protects only the profiles inheriting an inference default", () => {
    const runner = engine({busyAliases: ["a"]});
    const explicit = {...profile("a"), contextSize: 4096, gpuLayers: "10", device: "Vulkan0"};
    for (const field of ["contextSize", "gpuLayers", "device"] as const) {
      expect(inferenceDefaultReason(field, [explicit, profile("b")], runner)).toBeUndefined();
      expect(inferenceDefaultReason(field, [profile("a")], runner)).toMatch(/processing a request/);
    }
    expect(inferenceDefaultReason("contextSize", [{...explicit, contextSize: 0}], runner)).toBeUndefined();
    expect(inferenceDefaultReason("modelIdleTimeoutSeconds", [explicit], runner)).toMatch(/processing a request/);
    expect(inferenceDefaultReason("modelIdleTimeoutSeconds", [{...explicit, enabled: false}], runner)).toMatch(/processing a request/);
  });

  it("rechecks an open settings draft without blocking unrelated startup and download edits", () => {
    const saved = {...DEFAULT_SETTINGS, modelProfiles: [profile("a")]};
    const runner = engine({busyAliases: ["a"]});
    expect(runtimeDraftReason(saved, {...saved, contextSize: 4096}, runner, true)).toMatch(/processing a request/);
    expect(runtimeDraftReason(saved, {...saved, contextSize: 4096}, engine(), true)).toBeUndefined();
    expect(runtimeDraftReason(saved, {...saved, vulkanMemoryWorkaround: "on"}, engine(), true)).toMatch(/Stop the provider/);
    expect(runtimeDraftReason(saved, {...saved, cudaLargerLaunchQueues: !saved.cudaLargerLaunchQueues}, engine(), true)).toMatch(/Stop the provider/);
    expect(runtimeDraftReason(saved, {...saved, memoryReserveMib: 1024, runnerMemoryLimitMib: 8192, runnerVramLimitMib: 8192}, runner, true)).toBeUndefined();
    expect(runtimeDraftReason(saved, {...saved, vramReserveMib: 2048}, runner, true, undefined, devices)).toBeUndefined();
    expect(runtimeDraftReason(saved, {...saved, memoryProtectionMode:"custom", vramReserveMib: 2048}, runner, true, undefined, devices)).toMatch(/processing a request/);
    expect(runtimeDraftReason(saved, {...saved, appAutostart: true, downloadDirectory: "/another"}, runner, true)).toBeUndefined();
    expect(runtimeDraftReason(saved, {...saved, apiPort: 19000}, {...runner, pid: null}, true)).toBeUndefined();
  });
});


describe("memory protection modes", () => {
  it("blocks only mode changes that alter the active pool's fitted policy", () => {
    const busy = engine({busyAliases:["a"], activeRequests:1});
    const cpu = {...DEFAULT_SETTINGS, device:"none", modelProfiles:[profile("a")]};
    expect(runtimeDraftReason(cpu, {...cpu, memoryProtectionMode:"strict"}, busy, true, undefined, devices, 16 * 1024 ** 3)).toMatch(/processing/);
    expect(runtimeDraftReason(cpu, {...cpu, memoryProtectionMode:"custom"}, busy, true, undefined, devices, 16 * 1024 ** 3)).toBeUndefined();
    expect(runtimeDraftReason(cpu, {...cpu, memoryProtectionMode:"custom"}, busy, true, undefined, devices, 64 * 1024 ** 3)).toMatch(/processing/);
    const dedicated = {...cpu, device:"Vulkan0"};
    expect(runtimeDraftReason(dedicated, {...dedicated, memoryProtectionMode:"custom"}, busy, true, undefined, devices, 64 * 1024 ** 3)).toBeUndefined();
    expect(runtimeDraftReason(dedicated, {...dedicated, memoryProtectionMode:"relaxed"}, busy, true, undefined, devices, 64 * 1024 ** 3)).toMatch(/processing/);
    expect(runtimeDraftReason(dedicated, {...dedicated, memoryProtectionMode:"off"}, busy, true, undefined, devices, 64 * 1024 ** 3)).toMatch(/processing/);
  });
  it("ignores retained Custom fields under presets and Off", () => {
    const saved = {...DEFAULT_SETTINGS, device:"Vulkan0", modelProfiles:[profile("a")]};
    const busy = engine({busyAliases:["a"], activeRequests:1});
    const manual = {memoryReserveMib:8192, runnerMemoryLimitMib:8192, vramReserveMib:4096, runnerVramLimitMib:8192};
    expect(runtimeDraftReason(saved, {...saved, ...manual}, busy, true, undefined, devices, 64 * 1024 ** 3)).toBeUndefined();
    const off = {...saved, memoryProtectionMode:"off" as const};
    expect(runtimeDraftReason(off, {...off, ...manual}, busy, true, undefined, devices, 64 * 1024 ** 3)).toBeUndefined();
  });
  it("uses the Metal mode margin without applying hidden dedicated-VRAM Custom values", () => {
    const saved = {...DEFAULT_SETTINGS, device:"MTL0", modelProfiles:[profile("a")]};
    const busy = engine({busyAliases:["a"], activeRequests:1});
    expect(runtimeDraftReason(saved, {...saved, memoryProtectionMode:"custom"}, busy, true, undefined, devices, 16 * 1024 ** 3)).toBeUndefined();
    expect(runtimeDraftReason(saved, {...saved, memoryProtectionMode:"custom", vramReserveMib:4096}, busy, true, undefined, devices, 16 * 1024 ** 3)).toBeUndefined();
  });
  it("defers unknown hardware to the owner's exact preset check", () => {
    const saved = {...DEFAULT_SETTINGS, modelProfiles:[profile("a")]};
    expect(runtimeDraftReason(saved, {...saved,memoryProtectionMode:"off" as const}, engine({busyAliases:["a"],activeRequests:1}),true)).toBeUndefined();
  });
  it("protects affected work when disabling resets a custom fit margin", () => {
    const saved = {...DEFAULT_SETTINGS,memoryProtectionMode:"custom" as const,vramReserveMib:2048,modelProfiles:[profile("a")]};
    expect(runtimeDraftReason(saved,{...saved,memoryProtectionMode:"off" as const},engine({busyAliases:["a"],activeRequests:1}),true,undefined,devices)).toMatch(/processing/);
    const off = {...saved,memoryProtectionMode:"off" as const};
    expect(runtimeDraftReason(off,{...off,vramReserveMib:4096},engine({busyAliases:["a"],activeRequests:1}),true)).toBeUndefined();
  });
  it("protects only automatic fits on the affected pool and keeps fixed profiles editable", () => {
    const busy=engine({busyAliases:["a"],activeRequests:1});
    const cpu={...DEFAULT_SETTINGS,device:"none",modelProfiles:[profile("a")]};
    expect(memoryFitUpdateReason(cpu,busy,devices,"ram")).toMatch(/processing/);
    expect(memoryFitUpdateReason(cpu,busy,devices,"vram")).toBeUndefined();
    const metal={...cpu,device:"MTL0",memoryProtectionMode:"custom" as const};
    expect(memoryFitUpdateReason(metal,busy,devices,"ram")).toMatch(/processing/);
    expect(runtimeDraftReason(metal,{...metal,runnerMemoryLimitMib:8192},busy,true,undefined,devices)).toMatch(/processing/);
    const dedicated={...cpu,device:"Vulkan0"};
    expect(memoryFitUpdateReason(dedicated,busy,devices,"ram")).toBeUndefined();
    expect(memoryFitUpdateReason(dedicated,busy,devices,"vram")).toMatch(/processing/);
    expect(memoryFitUpdateReason({...dedicated,gpuLayers:"0"},busy,devices,"ram")).toMatch(/processing/);
    expect(memoryFitUpdateReason({...dedicated,gpuLayers:"0"},busy,devices,"vram")).toBeUndefined();
    expect(runtimeDraftReason(dedicated,{...dedicated,runnerMemoryLimitMib:8192},busy,true,undefined,devices)).toBeUndefined();
    const fixed={...metal,modelProfiles:[{...profile("a"),contextSize:4096,gpuLayers:"all",fit:"on" as const}]};
    expect(memoryFitUpdateReason(fixed,busy,devices,"all")).toBeUndefined();
    expect(memoryFitUpdateReason({...metal,modelProfiles:[{...profile("a"),fit:"off"}]},busy,devices,"all")).toBeUndefined();
    expect(memoryFitUpdateReason({...metal,memoryProtectionMode:"off" as const},busy,devices,"all")).toBeUndefined();
  });
});


describe("image configuration changes", () => {
  it("allows live metadata but protects active job associations", () => {
    const profile = {id:"image",apiAlias:"picture",name:"Picture",imageModelId:"bundle",enabled:true};
    const runner = {...engine(),imageJob:{profileAlias:"picture"}} as AppSnapshot["runner"];
    expect(imageConfigurationChangeReason(profile,{...profile,name:"Renamed",enabled:false},runner)).toBeUndefined();
    expect(imageConfigurationChangeReason(profile,{...profile,imageSize:{width:512,height:384}},runner)).toBeUndefined();
    for (const next of [undefined,{...profile,apiAlias:"new-name"},{...profile,imageModelId:"other"}])
      expect(imageConfigurationChangeReason(profile,next,runner)).toMatch(/Wait for image generation/);
    expect(imageConfigurationChangeReason(undefined,profile,runner)).toMatch(/Wait for image generation/);
    expect(imageConfigurationChangeReason(profile,{...profile,apiAlias:"new-name"},engine())).toBeUndefined();
  });
});
