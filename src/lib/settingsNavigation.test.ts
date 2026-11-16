import { describe, expect, it } from "vitest";
import { searchSettingsSections, SETTINGS_SECTIONS } from "./settingsNavigation";

describe("settings search", () => {
  it("finds concepts and group names as well as visible titles", () => {
    expect(searchSettingsSections("Vulkan").map(item => item.id)).toEqual(["provider-defaults"]);
    expect(searchSettingsSections("FileVault").map(item => item.id)).toEqual(["startup"]);
    expect(searchSettingsSections(" RAM ").map(item => item.id)).toEqual(["memory"]);
    expect(searchSettingsSections("hChat").map(item => item.id)).toContain("chat-tools");
  });
  it("requires all query words while retaining section order", () => {
    expect(searchSettingsSections("provider GPU").map(item => item.id)).toEqual(["provider-defaults"]);
    expect(searchSettingsSections("unmatched setting")).toEqual([]);
    expect(searchSettingsSections("")).toEqual(SETTINGS_SECTIONS);
  });
});
