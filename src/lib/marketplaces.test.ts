import { describe, expect, it } from "vitest";
import { marketplaceIcon, marketplaceLocation } from "./marketplaces";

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
});
