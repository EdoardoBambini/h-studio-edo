const highlightName = "hstudio-text-selection";
const highlightAttribute = "data-text-selection-highlight";
const embeddedMedia = 'img:not([alt=""]), video, audio, canvas, iframe, object, embed';

function isEditable(node: Node | null) {
  const element = node instanceof Element ? node : node?.parentElement;
  return !!element?.closest("input, textarea, select") ||
    (element instanceof HTMLElement && element.isContentEditable);
}

function selectsMedia(range: Range) {
  const root = range.commonAncestorContainer;
  return root instanceof Element && (root.matches(embeddedMedia) ||
    Array.from(root.querySelectorAll(embeddedMedia)).some(media => range.intersectsNode(media)));
}

export function initializeTextSelection() {
  if (typeof Highlight !== "function" || !globalThis.CSS?.highlights ||
    !CSS.supports(`selector(::highlight(${highlightName}))`)) return;

  const registry = CSS.highlights;
  const root = document.documentElement;
  const forcedColors = matchMedia("(forced-colors: active)");
  const clear = () => {
    registry.delete(highlightName);
    root.removeAttribute(highlightAttribute);
  };
  const update = () => {
    const selection = document.getSelection();
    if (!selection || selection.isCollapsed || !document.hasFocus() || forcedColors.matches ||
      isEditable(document.activeElement) || isEditable(selection.anchorNode) || isEditable(selection.focusNode)) {
      clear();
      return;
    }
    const ranges = Array.from({length: selection.rangeCount}, (_, index) => selection.getRangeAt(index));
    if (ranges.some(selectsMedia)) {
      clear();
      return;
    }
    // Highlight a copy for painting. The browser owns the selection and clipboard.
    registry.set(highlightName, new Highlight(...ranges.map(range => range.cloneRange())));
    root.toggleAttribute(highlightAttribute, true);
  };

  document.addEventListener("selectionchange", update);
  document.addEventListener("focusin", update);
  window.addEventListener("focus", update);
  window.addEventListener("blur", clear);
  forcedColors.addEventListener("change", update);
  update();
}
