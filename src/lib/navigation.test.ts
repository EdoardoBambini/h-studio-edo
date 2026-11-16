import { describe, expect, it } from "vitest";
import {
  sameLocation,
  visitLocation,
  forgetChatLocation,
  pageLocation,
  mainPage,
  type AppLocation,
} from "./navigation";

describe("workspace navigation", () => {
  it("groups Overview and API access under Home without merging their history", () => {
    expect(mainPage("overview")).toBe("overview");
    expect(mainPage("connections")).toBe("overview");
    expect(mainPage("library")).toBe("library");
    expect(pageLocation({page:"overview", section:"obsolete", itemId:"modal"})).toEqual({page:"overview"});
    const routes: AppLocation[] = [{page:"overview"}];
    const visited = visitLocation(routes, 0, {page:"connections"});
    expect(visited).toEqual({history:[{page:"overview"},{page:"connections"}],index:1});
    expect(visitLocation(visited.history, visited.index, {page:"overview"})).toEqual({
      history:[{page:"overview"},{page:"connections"},{page:"overview"}],index:2,
    });
  });
  it("keeps modal visits out of history while retaining actual subpages", () => {
    const routes: AppLocation[] = [{page: "overview"}, {page: "library"}];
    for (const itemId of ["qwen", "repo:owner/model", undefined]) {
      expect(visitLocation(routes, 1, {page: "library", itemId})).toEqual({history: routes, index: 1});
    }
    const plugins: AppLocation[] = [{page: "overview"}, {page: "integrations", section: "plugins"}];
    expect(visitLocation(plugins, 1, {page: "integrations", itemId: "a-plugin"})).toEqual({history: plugins, index: 1});
    expect(visitLocation(plugins, 1, {page: "integrations", section: "skills", itemId: "a-skill"})).toEqual({history: [...plugins, {page: "integrations", section: "skills"}], index: 2});
    expect(pageLocation({page: "help", section: "models"})).toEqual({page: "help", section: "models"});
    expect(pageLocation({page: "agent", chatId: "one"})).toEqual({page: "agent", chatId: "one"});
    expect(visitLocation([{page: "connections"}], 0, {page: "connections", section: "guide", itemId: "ssh"})).toEqual({history: [{page: "connections"}], index: 0});
    expect(pageLocation({page:"connections",section:"profiles"})).toEqual({page:"connections"});
  });
  it("normalizes settings groups and preserves real setting subpage history", () => {
    expect(pageLocation({page: "settings"})).toEqual({page: "settings", section: "preferences"});
    expect(pageLocation({page: "settings", section: "provider"})).toEqual({page: "settings", section: "provider-defaults"});
    expect(pageLocation({page: "settings", section: "chat-tools"})).toEqual({page: "settings", section: "chat-tools"});
    expect(pageLocation({page: "settings", section: "unknown"})).toEqual({page: "settings", section: "preferences"});
    const routes: AppLocation[] = [{page: "settings", section: "preferences"}];
    expect(visitLocation(routes, 0, {page: "settings", section: "memory"})).toEqual({history: [...routes, {page: "settings", section: "memory"}], index: 1});
    expect(visitLocation(routes, 0, {page: "settings", section: "general"})).toEqual({history: routes, index: 0});
  });
  it("records chat and sidebar subpage visits without duplicating the same route", () => {
    let history: AppLocation[] = [{ page: "overview" }];
    let index = 0;
    for (const next of [
      { page: "agent", chatId: "one" },
      { page: "agent", chatId: "two" },
      { page: "integrations", section: "skills" },
    ] as AppLocation[]) {
      ({ history, index } = visitLocation(history, index, next));
    }
    expect(history).toHaveLength(4);
    expect(
      visitLocation(history, index, { page: "integrations", section: "skills" })
        .history,
    ).toBe(history);
    expect(
      sameLocation(
        { page: "agent", chatId: "one" },
        { page: "agent", chatId: "two" },
      ),
    ).toBe(false);
  });
  it("drops forward history after a new visit from an earlier location", () => {
    const routes: AppLocation[] = [
      { page: "overview" },
      { page: "library" },
      { page: "agent", chatId: "one" },
    ];
    expect(
      visitLocation(routes, 1, { page: "help", section: "models" }),
    ).toEqual({
      history: [routes[0], routes[1], { page: "help", section: "models" }],
      index: 2,
    });
  });
  it("removes permanently deleted chats from history without losing the current page", () => {
    const routes: AppLocation[] = [
      { page: "overview" },
      { page: "agent", chatId: "gone" },
      { page: "library" },
      { page: "agent", chatId: "kept" },
    ];
    expect(forgetChatLocation(routes, 2, "gone")).toEqual({
      history: [routes[0], routes[2], routes[3]],
      index: 1,
    });
    expect(forgetChatLocation(routes, 1, "gone")).toEqual({
      history: [
        routes[0],
        { page: "agent", chatId: null },
        routes[2],
        routes[3],
      ],
      index: 1,
    });
  });
});
