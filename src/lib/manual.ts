const DOCS_URL = "https://github.com/hammon5tl/h-studio/blob/main/docs/";

export type ManualAction = "home" | "chat" | "models" | "connections" | "plugins" | "skills" | "settings" | "provider" | "sharing" | "startup" | "memory" | "providerDefaults" | "chatSettings" | "chatTools" | "chatInstructions" | "webSearch";
export interface ManualChapter {
  id: string;
  title: string;
  markdown: string;
  sections: ReturnType<typeof manualSections>;
}

/** UI names are deliberately allowlisted: guide links can navigate, never run setup. */
export function manualActionForLabel(label: string): ManualAction | undefined {
  const names: Record<string, ManualAction> = {
    Home: "home", "Home → Overview": "home", "Home → API access": "connections", hChat: "chat", Models: "models", Settings: "settings",
    "API access": "connections", "Model settings": "models", "Models → Model settings": "models",
    "How to connect": "connections", "API access → How to connect": "connections",
    "Extensions": "plugins", "Extensions → Plugins": "plugins", "Extensions → Skills": "skills",
    "Provider control panel": "provider", "Chat sharing": "sharing", "hChat → Chat sharing": "sharing",
    "Settings → General": "settings", "Settings → App preferences": "settings", "Settings → Desktop startup": "startup",
    "Settings → Memory protection": "memory", "Settings → Provider defaults": "providerDefaults",
    "Settings → Chat sharing": "chatSettings", "Settings → hChat": "chatSettings",
    "Settings → Tools": "chatTools", "Settings → Instructions": "chatInstructions", "Settings → Web search": "webSearch",
  };
  return names[label.replace(/\s+/g, " ").trim()];
}

/** Split only real H2s; fenced examples and the repository contents stay intact. */
export function manualDocument(markdown: string): { introduction: string; chapters: ManualChapter[] } {
  const chapters: ManualChapter[] = [];
  const introduction: string[] = [];
  let current: ManualChapter | undefined;
  let contents = false;
  let fence: string | null = null;
  for (const line of markdown.split("\n")) {
    const marker = line.match(/^\s*(`{3,}|~{3,})/);
    if (marker) {
      if (!fence) fence = marker[1];
      else if (marker[1][0] === fence[0] && marker[1].length >= fence.length) fence = null;
    }
    const heading = !fence && !marker ? line.match(/^##\s+(.+?)\s*#*\s*$/) : null;
    if (heading) {
      contents = heading[1] === "Contents";
      if (contents) { current = undefined; continue; }
      const title = heading[1].replace(/\[([^\]]+)\]\([^)]*\)/g, "$1").replace(/[*_`]/g, "");
      current = {id: `manual-${manualHeadingId(title)}`, title, markdown: `${line}\n`, sections: []};
      chapters.push(current);
      continue;
    }
    if (contents) continue;
    if (current) current.markdown += `${line}\n`;
    else introduction.push(line);
  }
  for (const chapter of chapters) chapter.sections = manualSections(chapter.markdown);
  return {introduction: introduction.join("\n").trim(), chapters};
}

export function manualChapterForSection(chapters: ManualChapter[], id?: string): ManualChapter | undefined {
  return id ? chapters.find(chapter => chapter.sections.some(section => section.id === id)) : undefined;
}

export function searchManualChapters(chapters: ManualChapter[], query: string): ManualChapter[] {
  const terms = query.toLocaleLowerCase().trim().split(/\s+/).filter(Boolean);
  return terms.length ? chapters.filter(chapter => terms.every(term => chapter.markdown.toLocaleLowerCase().includes(term))) : chapters;
}

export function manualHeadingId(text: string): string {
  return text.toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").trim().replace(/\s/g, "-");
}

export function manualSections(markdown: string): { id: string; title: string; level: number }[] {
  let fence: string | null = null;
  return markdown.split("\n").flatMap(line => {
    const marker = line.match(/^\s*(`{3,}|~{3,})/);
    if (marker) {
      if (!fence) fence = marker[1];
      else if (marker[1][0] === fence[0] && marker[1].length >= fence.length) fence = null;
      return [];
    }
    if (fence) return [];
    const heading = line.match(/^(#{2,3})\s+(.+?)\s*#*\s*$/);
    if (!heading || heading[2] === "Contents") return [];
    const title = heading[2].replace(/\[([^\]]+)\]\([^)]*\)/g, "$1").replace(/[*_`]/g, "");
    return [{id: `manual-${manualHeadingId(title)}`, title, level: heading[1].length}];
  });
}

/** Section links stay in the bundled manual; detailed repository docs open externally. */
export function manualLink(href: string): string | undefined {
  if (href.startsWith("#")) return `#manual-${href.slice(1)}`;
  if (/^(?:\.\/)?[A-Z][A-Z_0-9-]*\.md(?:#[a-z0-9-]+)?$/.test(href)) {
    return new URL(href, DOCS_URL).href;
  }
  try {
    const url = new URL(href);
    if (url.protocol === "https:" && !url.username && !url.password) return url.href;
  } catch { /* Unknown relative links remain text. */ }
  return undefined;
}
