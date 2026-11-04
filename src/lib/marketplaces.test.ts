import { describe, expect, it } from "vitest";
import { marketplaceIcon, loadMarketplacePages, marketplaceLocation, moveMarketplaceSource, orderMarketplaceEntries } from "./marketplaces";

describe("marketplace setup", () => {
  it("accepts public HTTPS source URLs and explicitly selected absolute files", () => {
    for (const value of ["https://github.com/openai/skills", "https://example.com/catalog.json?version=2", "/home/user/catalog.json", "C:\\Users\\user\\catalog.json", "\\\\server\\share\\catalog.json"])
      expect(marketplaceLocation(` ${value} `)).toBe(value);
  });
  it("rejects URL credentials and native credential query key names", () => {
    for (const value of ["", "catalog.json", "http://example.com/catalog.json", "https://user:password@example.com/catalog.json", "https://example.com/catalog.json#", "https://example.com:0/catalog.json"])
      expect(() => marketplaceLocation(value)).toThrow();
    for (const key of ["token", "api_key", "APIKEY", "key", "secret", "password", "authorization", "access_token", "%61pi_key"])
      expect(() => marketplaceLocation(`https://example.com/catalog.json?${key}=private`)).toThrow("Keep credentials out");
  });
  it("renders only inert embedded raster package icons", () => {
    expect(marketplaceIcon("data:image/png;base64,aGVsbG8=")).toBe("data:image/png;base64,aGVsbG8=");
    for (const value of [null, undefined, "https://tracker.example/icon.png", "javascript:alert(1)", "data:image/svg+xml;base64,aGVsbG8=", "data:text/html;base64,aGVsbG8=", "data:image/png;base64,invalid!"])
      expect(marketplaceIcon(value)).toBeUndefined();
  });
  it("groups mixed/search results by source priority without replacing per-source relevance", () => {
    const entries = [{id:"a1",sourceId:"a"},{id:"b2",sourceId:"b"},{id:"removed",sourceId:"gone"},{id:"b1",sourceId:"b"},{id:"a2",sourceId:"a"}];
    expect(orderMarketplaceEntries(entries, [{id:"b"},{id:"a"}]).map(entry => entry.id)).toEqual(["b2","b1","a1","a2","removed"]);
    expect(entries[0].id).toBe("a1");
  });
  it("moves source cards forward/backward using the same order for drag and keyboard controls", () => {
    const sources = [{id:"a"},{id:"b"},{id:"c"}];
    expect(moveMarketplaceSource(sources,"a",2).map(source => source.id)).toEqual(["b","c","a"]);
    expect(moveMarketplaceSource(sources,"c",0).map(source => source.id)).toEqual(["c","a","b"]);
    for (const [id,index] of [["gone",1],["a",-1],["a",3],["a",0.5]] as const)
      expect(moveMarketplaceSource(sources,id,index)).toEqual(sources);
    expect(sources.map(source => source.id)).toEqual(["a","b","c"]);
  });
  it("orders downloaded local files from durable source receipts, leaving imported/unknown files stable", () => {
    const models=[{id:"imported",marketplaceSourceId:null},{id:"hf",marketplaceSourceId:"huggingface"},{id:"custom",marketplaceSourceId:"team-models"},{id:"old"}];
    expect(orderMarketplaceEntries(models,[{id:"team-models"},{id:"huggingface"}]).map(model=>model.id)).toEqual(["custom","hf","imported","old"]);
  });
});


describe("progressive marketplace reads", () => {
  it("publishes ready results without waiting for a slow source and isolates its failure", async () => {
    let rejectSlow!: (error: Error) => void;
    const slow = new Promise<string>((_, reject) => {rejectSlow = reject;});
    const pages: string[] = [], failures: string[] = [];
    let complete = false;
    const pending = loadMarketplacePages(["slow", "fast"], id => id === "slow" ? slow : Promise.resolve("ready"), (id, value) => {pages.push(`${id}:${value}`);}, id => {failures.push(id);}).then(() => {complete = true;});
    await Promise.resolve();await Promise.resolve();
    expect(pages).toEqual(["fast:ready"]);expect(complete).toBe(false);
    rejectSlow(Error("Offline"));await pending;
    expect(pages).toEqual(["fast:ready"]);expect(failures).toEqual(["slow"]);expect(complete).toBe(true);
  });
});
