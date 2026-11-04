import {describe, expect, it} from "vitest";
import {groupChatSessions} from "./chatSidebar";

describe("hChat sidebar groups", () => {
  it("groups canonical project paths and keeps unlinked chats in recent order", () => {
    const chats = [
      {id: "project-latest", projectDirectory: "/home/user/work"},
      {id: "recent-latest", projectDirectory: ""},
      {id: "other-project", projectDirectory: "/home/user/other"},
      {id: "project-older", projectDirectory: "/home/user/work"},
      {id: "recent-older", projectDirectory: ""},
    ];
    const result = groupChatSessions(chats);
    expect(result.projects.map(project => project.name)).toEqual(["work", "other"]);
    expect(result.projects[0].chats.map(chat => chat.id)).toEqual(["project-latest", "project-older"]);
    expect(result.recent.map(chat => chat.id)).toEqual(["recent-latest", "recent-older"]);
    expect(result.projects[0].chats[0]).toBe(chats[0]);
    expect([...result.projects.flatMap(project => project.chats), ...result.recent]).toHaveLength(chats.length);
  });
  it("distinguishes folders sharing a name and handles host paths on all OSes", () => {
    const result = groupChatSessions([
      {projectDirectory: "/one/project"}, {projectDirectory: "/two/project"},
      {projectDirectory: "C:\\Users\\me\\work"}, {projectDirectory: "\\\\server\\share"},
      {projectDirectory: "/"},
    ]);
    expect(result.projects).toHaveLength(5);
    expect(result.projects.map(project => project.name)).toEqual(["project", "project", "work", "share", "/"]);
  });
});
