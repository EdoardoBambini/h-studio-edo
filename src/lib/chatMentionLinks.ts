import type { Root, RootContent, PhrasingContent } from "mdast";
import type { Plugin } from "unified";

export interface MentionTarget {
  href: string;
  label: string;
  aliases?: string[];
  autoLink?: boolean;
}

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

function aliasKey(value: string) {
  return value.replace(/\s*(?:→|>|›)\s*/g, " > ").replace(/\s+/g, " ").trim().toLocaleLowerCase();
}
function pathLabel(value: string) {
  return value.replace(/^["']|["']$/g, "");
}
function inlineLink(label: string, url: string): PhrasingContent {
  return {type: "link", url, children: [{type: "text", value: label}]};
}

const plugins = new WeakMap<MentionTarget[], Plugin<[], Root>>();
/** Share the lookup/regex across a transcript; only the visible Markdown is visited. */
export function chatMentionPlugin(targets: MentionTarget[]): Plugin<[], Root> {
  let plugin = plugins.get(targets);
  if (!plugin) { plugin = createMentionPlugin(targets); plugins.set(targets, plugin); }
  return plugin;
}
/** Operate on parsed prose, never fenced code, HTML, existing links or image alt text. */
function createMentionPlugin(targets: MentionTarget[]): Plugin<[], Root> {
  const exact = new Map<string, string | null>();
  const automatic: {alias: string; href: string}[] = [];
  for (const target of targets) {
    for (const alias of new Set([target.label, ...(target.aliases || [])])) {
      const key = aliasKey(alias);
      if (exact.has(key) && exact.get(key) !== target.href) exact.set(key, null);
      else exact.set(key, target.href);
      if (target.autoLink && /(?:→|>|›)/.test(alias)) automatic.push({alias, href: target.href});
    }
  }
  const paths = [...new Set(automatic.map(item => aliasKey(item.alias)))].filter(alias => exact.get(alias));
  paths.sort((a, b) => b.length - a.length);
  const escaped = paths.map(alias => alias.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replace(/\s*(?:→|>|›)\s*/g, "\\s*(?:→|>|›)\\s*"));
  const aliases = escaped.length ? new RegExp(`(?<![\\p{L}\\p{N}_])(?:${escaped.join("|")})(?![\\p{L}\\p{N}_])`, "giu") : undefined;
  const contextualNames = [...exact.keys()].filter(key => key.length > 2 && !/[>→›]/.test(key)).sort((a, b) => b.length - a.length)
    .map(name => name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const contextual = contextualNames.length ? new RegExp(`(?<![\\p{L}\\p{N}_])(?:${contextualNames.join("|")})(?![\\p{L}\\p{N}_])`, "giu") : undefined;
  const barePath = /(?<![\p{L}\p{N}_:/\\])(?:~\/|\/(?=[\p{L}\p{N}_.-])|[a-z]:[\\/]|\\\\[^\s\\]+\\)[^\s<>"'`]+/giu;
  function textLinks(value: string): PhrasingContent[] {
    const candidates: {start: number; end: number; label: string; href: string}[] = [];
    if (aliases) {
      aliases.lastIndex = 0;
      for (const match of value.matchAll(aliases)) {
        const href = exact.get(aliasKey(match[0]));
        if (href) candidates.push({start: match.index!, end: match.index! + match[0].length, label: match[0], href});
      }
    }
    if (contextual) {
      contextual.lastIndex = 0;
      for (const match of value.matchAll(contextual)) {
        const prefix = value.slice(Math.max(0, match.index! - 32), match.index);
        if (!/\b(?:open|go to|navigate to|visit|apri|vai (?:su|a|in)|entra in)\s+["“']?$/iu.test(prefix)) continue;
        const href = exact.get(aliasKey(match[0]));
        if (href) candidates.push({start: match.index!, end: match.index! + match[0].length, label: match[0], href});
      }
    }
    barePath.lastIndex = 0;
    for (const match of value.matchAll(barePath)) {
      let label = match[0].replace(/[.,;!?]+$/, "");
      while (label.endsWith(")") && (label.match(/\)/g)?.length || 0) > (label.match(/\(/g)?.length || 0)) label = label.slice(0, -1);
      if (validHostPath(label)) candidates.push({start: match.index!, end: match.index! + label.length, label, href: hostPathHref(label)});
    }
    candidates.sort((a, b) => a.start - b.start || b.end - a.end);
    const nodes: PhrasingContent[] = [];
    let offset = 0;
    for (const match of candidates) {
      if (match.start < offset) continue;
      if (match.start > offset) nodes.push({type: "text", value: value.slice(offset, match.start)});
      nodes.push(inlineLink(match.label, match.href)); offset = match.end;
    }
    if (offset < value.length) nodes.push({type: "text", value: value.slice(offset)});
    return nodes;
  }
  return () => tree => {
    function visit(parent: {children: RootContent[]}, formatted = false) {
      parent.children = parent.children.flatMap<RootContent>(node => {
        if (node.type === "inlineCode") {
          const href = exact.get(aliasKey(node.value));
          const path = pathLabel(node.value);
          return href ? [inlineLink(node.value, href)] : validHostPath(path) ? [inlineLink(node.value, hostPathHref(path))] : [node];
        }
        if (node.type === "text") {
          const exactHref = formatted && exact.get(aliasKey(node.value));
          return exactHref ? [inlineLink(node.value, exactHref)] : textLinks(node.value);
        }
        if ("children" in node && !["link", "linkReference", "image", "imageReference"].includes(node.type))
          visit(node as {children: RootContent[]}, node.type === "strong" || formatted);
        return [node];
      }) as RootContent[];
    }
    visit(tree);
  };
}
