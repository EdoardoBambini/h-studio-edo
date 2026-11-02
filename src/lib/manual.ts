const DOCS_URL = "https://github.com/hammon5tl/h-studio/blob/main/docs/";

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
