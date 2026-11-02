import { describe, expect, it } from "vitest";
import { isThemePreference, resolveTheme } from "./theme";

describe("appearance selection", () => {
  it("follows the OS only in automatic mode", () => {
    expect(resolveTheme("system", true)).toBe("dark");
    expect(resolveTheme("system", false)).toBe("light");
    expect(resolveTheme("light", true)).toBe("light");
    expect(resolveTheme("dark", false)).toBe("dark");
  });
  it("accepts only supported stored preferences", () => {
    for (const value of ["system", "light", "dark"]) expect(isThemePreference(value)).toBe(true);
    for (const value of ["automatic", "", null, undefined, 0, {}]) expect(isThemePreference(value)).toBe(false);
  });
});
