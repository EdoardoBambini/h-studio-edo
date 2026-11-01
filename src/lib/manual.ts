const DOCS_URL = "https://github.com/hammon5tl/h-studio/blob/main/docs/";

export function manualHeadingId(text: string): string {
  return text.toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, "").trim().replace(/\s/g, "-");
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
