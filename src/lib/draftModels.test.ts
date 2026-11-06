import { describe, expect, it } from "vitest";
import { draftCandidates, chatProfileModelReason } from "./draftModels";
import type { ScannedModel } from "./types";
const model = (name: string, override: Partial<ScannedModel> = {}): ScannedModel => ({id: name, name, path: `/models/${name}.gguf`, sizeBytes: 100, quantization: "Q4_0", architecture: "llama", contextLength: 8192, isAuxiliary: false, exposed: false, modifiedAt: null, ...override});
describe("speculative draft selection", () => {
  const target = model("target"), small = model("small"), projector = model("projector", {role: "projector", isAuxiliary: true}), adapter = model("adapter", {role: "adapter", isAuxiliary: true});
  const mtp = model("renamed-head", {architecture: "qwen35", role: "draft", isAuxiliary: true}), dflash = model("dflash", {architecture: "dflash", role: "draft", isAuxiliary: true}), eagle = model("eagle", {architecture: "eagle3", role: "draft", isAuxiliary: true});
  const files = [target, small, projector, adapter, mtp, dflash, eagle, model("bad", {error: "Removed tensor type"})];
  it("allows complete small language models as ordinary draft candidates", () => {
    expect(draftCandidates(files, "draft-simple", target.path)).toEqual([small]);
  });
  it("separates dedicated draft architectures without offering projectors or adapters", () => {
    expect(draftCandidates(files, "draft-mtp", target.path)).toEqual([mtp]);
    expect(draftCandidates(files, "draft-dflash", target.path)).toEqual([dflash]);
    expect(draftCandidates(files, "draft-eagle3", target.path)).toEqual([eagle]);
  });
  it("keeps uninspected MTP filename hints available without treating embedded MTP as a helper", () => {
    const head = model("mtp-Qwen", {isAuxiliary: true});
    const main = model("Qwen", {architecture: "qwen35", role: "primary"});
    expect(draftCandidates([head, main], "draft-mtp", target.path)).toEqual([head]);
    expect(draftCandidates([head, main], "draft-simple", target.path)).toEqual([main]);
    const next = model("renamed-next-head", {architecture: "qwen3next", role: "draft", isAuxiliary: true});
    expect(draftCandidates([next], "draft-mtp", target.path)).toEqual([next]);
  });
  it("keeps embeddings valid files without offering generative or draft profiles", () => {
    const embedding = model("encoder", {role: "embedding", isAuxiliary: false});
    expect(chatProfileModelReason(embedding)).toContain("Embedding");
    expect(chatProfileModelReason(small)).toBeUndefined();
    expect(chatProfileModelReason(projector)).toContain("Auxiliary");
    expect(draftCandidates([embedding, small], "draft-simple", target.path)).toEqual([small]);
  });
});
