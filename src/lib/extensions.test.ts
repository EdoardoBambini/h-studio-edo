import { expect, it } from "vitest";
import { extensionFilters, matchesExtensionFilter, installedPackageKey, packageForInstalledId, connectionCanEdit } from "./extensions";

it("keeps public/downloaded connection metadata read-only and permits custom configuration", () => {
  const sources = [{id: "public", builtin: true}, {id: "custom", builtin: false}];
  const packages = [{sourceId: "public", id: "tools", installedIntegrationIds: ["public-connection"], installedSkillIds: []}, {sourceId: "custom", id: "own-tools", installedIntegrationIds: ["custom-connection"], installedSkillIds: []}];
  expect(connectionCanEdit({id: "manual"}, packages, sources)).toBe(true);
  expect(connectionCanEdit({id: "downloaded", catalogId: "rea"}, packages, sources)).toBe(false);
  expect(connectionCanEdit({id: "public-connection"}, packages, sources)).toBe(false);
  expect(connectionCanEdit({id: "custom-connection"}, packages, sources)).toBe(true);
  expect(connectionCanEdit({id: "public-connection"}, packages, [])).toBe(false);
});

it("keeps All as the default and exposes System only for skills", () => {
  expect(extensionFilters("plugins")).toEqual(["all", "public", "custom"]);
  expect(extensionFilters("skills")).toEqual(["all", "public", "system", "custom"]);
  for (const origin of ["public", "system", "custom"] as const) {
    expect(matchesExtensionFilter("all", origin)).toBe(true);
    for (const filter of ["public", "system", "custom"] as const)
      expect(matchesExtensionFilter(filter, origin)).toBe(filter === origin);
  }
});
it("resolves installed package identity by receipt IDs rather than display names", () => {
  const first = {sourceId: "public", id: "same-name", name: "Tools", installedIntegrationIds: ["connection-a"], installedSkillIds: ["skill-a"]};
  const second = {sourceId: "custom", id: "same-name", name: "Tools", installedIntegrationIds: ["connection-b"], installedSkillIds: ["skill-b"]};
  expect(packageForInstalledId([first, second], "connection-b")).toBe(second);
  expect(packageForInstalledId([first, second], "skill-a")).toBe(first);
  expect(packageForInstalledId([first, second], installedPackageKey(second))).toBe(second);
  expect(packageForInstalledId([first, second], "Tools")).toBeUndefined();
  expect(installedPackageKey(first)).not.toBe(installedPackageKey(second));
});
