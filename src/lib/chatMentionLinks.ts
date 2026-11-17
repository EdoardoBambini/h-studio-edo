/** Private UI URLs never become browser/file-protocol navigation. */
export function hostPathHref(path: string): string {
  return `hstudio://path?path=${encodeURIComponent(path)}`;
}
export function pathFromHref(href: string): string | undefined {
  try {
    const url = new URL(href);
    if (url.protocol !== "hstudio:" || url.hostname !== "path" || url.username || url.password
      || url.port || url.hash || url.pathname && url.pathname !== "/") return;
    const keys = [...url.searchParams.keys()];
    if (keys.length !== 1 || keys[0] !== "path") return;
    const path = url.searchParams.get("path");
    return path && validHostPath(path) ? path : undefined;
  } catch { return; }
}
export function validHostPath(path: string): boolean {
  return path.length <= 4096 && !/[\u0000-\u001f\u007f]/.test(path)
    && (/^(?:\/(?!\/)|~\/|[a-z]:[\\/]|\.\.?[\\/])/i.test(path)
      || !/[:?*<>|]/.test(path) && /^(?:[\p{L}\p{N}_@.-]+[\\/][^\r\n]*|[\p{L}\p{N}_@-]+\.[a-z][a-z\d]{0,11})$/iu.test(path));
}

/** Markdown file links can use ordinary absolute paths, without teaching a protocol. */
export function markdownPath(href: string): string | undefined {
  if (validHostPath(href)) {
    try { const decoded = decodeURIComponent(href); return validHostPath(decoded) ? decoded : undefined; } catch { return; }
  }
  try {
    const url = new URL(href);
    if (url.protocol !== "file:" || url.host && url.host !== "localhost" || url.search || url.hash) return;
    const decoded = decodeURIComponent(url.pathname);
    const path = /^\/[a-z]:\//i.test(decoded) ? decoded.slice(1) : decoded;
    return validHostPath(path) ? path : undefined;
  } catch { return; }
}
