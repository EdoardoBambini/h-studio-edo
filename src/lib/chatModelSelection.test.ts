import {describe, expect, it} from "vitest";
import {availableChatConfigurations, configurationSelection, initialChatSelection, resolveChatConfiguration} from "./chatModelSelection";
import {DEFAULT_SETTINGS} from "./bridge";
import type {AgentSession} from "./agent";
import type {ModelProfile, ScannedModel} from "./types";

const model = { id: "model-default", apiAlias: "renamed", modelPath: "/model.gguf", isDefault: true, enabled: false} as ModelProfile;
const image = {id: "image-default", apiAlias: "picture", imageModelId: "bundle", isDefault: true, name: "Image", enabled: false};
const draft = {id:"", profileAlias:"", profileId:null, externalModelId:null, config:DEFAULT_SETTINGS.chat} as AgentSession;

describe("stable local model selections", () => {
  it("groups variants below their model, accepts canonical identities and excludes auxiliary or missing files", () => {
    const variant = {...model, id:"variant", modelPath:"/a-symlink.gguf", isDefault:false};
    const auxiliary = {...model, id:"aux", modelPath:"/draft.gguf"};
    const missing = {...model, id:"missing", modelPath:"/missing.gguf"};
    const file = {id:"file", path:"/actual/model.gguf", configurationIds:[model.id, variant.id], isAuxiliary:false} as ScannedModel;
    const draftFile = {id:"draft", path:auxiliary.modelPath, isAuxiliary:true} as ScannedModel;
    expect(availableChatConfigurations([variant, auxiliary, missing, model], [file, draftFile])).toEqual([model, variant]);
  });
  it("resolves text and image configurations by identity after aliases change, including unexposed models", () => {
    expect(resolveChatConfiguration({...draft, profileId:model.id, profileAlias:"old-name"}, [model], [image]).profile).toBe(model);
    expect(resolveChatConfiguration({...draft, profileId:image.id, profileAlias:"image-profile:old-name"}, [model], [image]).imageProfile).toBe(image);
    expect(configurationSelection(model.id)).toBe("configuration:model-default");
  });
  it("does not substitute a surviving alias when the selected configuration was removed", () => {
    const missing = {...draft, profileId:"removed", profileAlias:model.apiAlias};
    expect(resolveChatConfiguration(missing, [model], [image])).toEqual({profile:undefined, imageProfile:undefined});
    expect(initialChatSelection(missing, [model], [image], "external")).toBe(missing);
  });
  it("retains alias-only selections for the owner to bind and never treats external models as local", () => {
    expect(resolveChatConfiguration({...draft, profileAlias:model.apiAlias}, [model], [image]).profile).toBe(model);
    expect(resolveChatConfiguration({...draft, profileAlias:"image-profile:picture"}, [model], [image]).imageProfile).toBe(image);
    expect(resolveChatConfiguration({...draft, profileId:model.id, externalModelId:"external"}, [model], [image])).toEqual({});
  });
  it("uses an automatic default for a fresh draft rather than choosing an arbitrary variant", () => {
    const variant = {...model, id:"variant", apiAlias:"variant", isDefault:false};
    expect(initialChatSelection(draft, [variant, model], [image], "external")).toMatchObject({profileId:model.id, profileAlias:model.apiAlias, externalModelId:null});
    expect(initialChatSelection(draft, [], [image], null)).toMatchObject({profileId:image.id, profileAlias:"image-profile:picture", externalModelId:null});
    const external = {...draft, externalModelId:"external"};
    expect(initialChatSelection(external, [model], [image])).toBe(external);
  });
});
