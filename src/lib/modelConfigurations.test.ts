import { describe, expect, it } from "vitest";
import { configurationModel, createModelVariant, imageDefault, modelDefault } from "./modelConfigurations";
import type { ModelProfile } from "./types";
import type { ImageProfile } from "./imageProfiles";

describe("model configurations", () => {
  it("resolves the explicit default rather than the first variant or a display name", () => {
    const variant = {id:"v",modelPath:"/a.gguf",isDefault:false,name:"A"} as ModelProfile;
    const main = {...variant,id:"main",name:"Renamed",apiAlias:"changed",isDefault:true};
    expect(modelDefault([variant,main],"/a.gguf")).toBe(main);
    expect(modelDefault([variant],"/a.gguf")).toBeUndefined();
    expect(modelDefault([main],"/symlink.gguf","main")).toBe(main);
    const linked = {path:"/real/a.gguf",configurationIds:["v","main"]} as import("./types").ScannedModel;
    expect(configurationModel(variant,[linked])).toBe(linked);
    const image = {id:"image",imageModelId:"bundle",isDefault:true} as ImageProfile;
    expect(imageDefault([image],"bundle")).toBe(image);
  });
  it("copies overrides without duplicating weights or sharing mutable draft settings", () => {
    const main = {id:"main",isDefault:true,apiAlias:"qwen",name:"Qwen",modelPath:"/a.gguf",enabled:false,
      contextSize:32768,visionMode:"off",accelerationMode:"off",draft:{modelPath:"/draft.gguf",draftMax:4}} as ModelProfile;
    const copy = createModelVariant(main,[main,{...main,apiAlias:"qwen-variant"}],"new-id");
    expect(copy).toMatchObject({id:"new-id",isDefault:false,apiAlias:"qwen-variant-2",modelPath:"/a.gguf",enabled:false,
      visionMode:"off",accelerationMode:"off",contextSize:32768});
    copy.draft!.draftMax = 8;
    expect(main.draft!.draftMax).toBe(4);
  });
});
