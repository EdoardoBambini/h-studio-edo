/** The host canonicalizes projectDirectory before it saves a chat. Keep the full
 * path as the group identity: equal folder names are not equal projects. */
export function groupChatSessions<T extends {projectDirectory: string}>(sessions: readonly T[]) {
  const projects = new Map<string, {path: string; name: string; chats: T[]}>();
  const recent: T[] = [];
  for (const chat of sessions) {
    const path = chat.projectDirectory;
    if (!path) { recent.push(chat); continue; }
    let project = projects.get(path);
    if (!project) {
      project = {path, name: path.split(/[\\/]/).filter(Boolean).at(-1) || path, chats: []};
      projects.set(path, project);
    }
    project.chats.push(chat);
  }
  return {projects: [...projects.values()], recent};
}
