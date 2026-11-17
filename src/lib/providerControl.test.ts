import { describe,expect,it } from "vitest";
import {idleLabel,modelAction,modelActionBlocked,modelControlState,type ProviderModelControl} from "./providerControl";
const model=(patch:Partial<ProviderModelControl>={}):ProviderModelControl=>({id:"one",name:"One",enabled:true,state:"unloaded",activeRequests:0,contextSize:null,idleRemainingSeconds:null,idleCountdownEstimated:true,error:null,...patch});
describe("provider model controls",()=>{
  it("reports native loading progress even with an inference request waiting",()=>{
    expect(modelControlState(model({state:"loading",activeRequests:1,loadProgress:42,loadStage:"model"}))).toBe("Loading 42%");
    expect(modelControlState(model({state:"loading",loadProgress:15,loadStage:"draft"}))).toBe("Loading · Draft model 15%");
    expect(modelControlState(model({state:"loaded",loadProgress:99}))).toBe("Ready");
  });
  it("never offers a destructive action on an active or transitioning model",()=>{
    for(const state of ["loading","unloading","transitioning"]) expect(modelActionBlocked(model({state}),true)).toMatch(/operation/);
    expect(modelActionBlocked(model({state:"loaded",activeRequests:1}),true)).toMatch(/requests/);
    expect(modelControlState(model({state:"loaded",activeRequests:2}))).toBe("2 active requests");
  });
  it("distinguishes a released model from a resident model",()=>{
    expect(modelAction(model({state:"sleeping"}))).toBe("load");
    expect(modelControlState(model({state:"sleeping"}))).toBe("Released");
    expect(modelAction(model({state:"loaded"}))).toBe("unload");
    expect(modelActionBlocked(model({state:"loaded"}),true)).toBeNull();
  });
  it("requires an online provider and permits models hidden from harnesses",()=>{
    expect(modelActionBlocked(model(),false)).toMatch(/Start the provider/);
    expect(modelActionBlocked(model({enabled:false}),true)).toBeNull();
    expect(modelControlState(model({enabled:false,state:"loaded"}))).toBe("Ready");
    expect(modelActionBlocked(model({available:false,error:"The model file is missing."}),true)).toBe("The model file is missing.");
    expect(modelActionBlocked(model({state:"failed",available:true}),true)).toBeNull();
  });
  it("labels the idle countdown as estimated and never negative",()=>{
    expect(idleLabel(65)).toBe("≈1m 5s until release");
    expect(idleLabel(-3)).toBe("≈0s until release");
    expect(idleLabel(2.4)).toBe("≈3s until release");
  });
});
