import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { HTMLAttributes, KeyboardEvent, PointerEvent, ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isNative } from "./lib/bridge";
import {
  watchScrollPointer,
  type NativePointerSample,
} from "./lib/nativeScrollDrag";
import { createPortal, flushSync } from "react-dom";
import "./scroll-edges.css";
import {
  draggedScrollOffset,
  scrollbarMetrics,
  type ScrollAxis,
  type ScrollbarMetrics,
} from "./lib/scrollbars";

interface ScrollTrack {
  id: string;
  host: HTMLElement;
  surface: HTMLElement;
  axis: ScrollAxis;
  top: number;
  left: number;
  metrics: ScrollbarMetrics;
  offset: number;
}

interface ScrollFade {
  id: string;
  top: number;
  left: number;
  width: number;
  height: number;
  color: string;
  direction: string;
  clips: string[];
  surface: HTMLElement;
}

/** Resolve the scroll container's background layer, never its child content.
 * Transparent scroll regions inherit their card/page; alpha fills are flattened
 * against ancestors so the opaque fade matches that layer's visible color. */
function scrollSurfaceColor(host: HTMLElement) {
  const layers: string[] = [];
  for (let node: HTMLElement | null = host; node; node = node.parentElement) {
    layers.push(getComputedStyle(node).backgroundColor);
  }
  const base = getComputedStyle(host).getPropertyValue("--bg").trim() || "#171717";
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const context = canvas.getContext("2d");
  if (!context) return layers.find(color => color !== "rgba(0, 0, 0, 0)" && color !== "transparent") || base;
  context.fillStyle = base;
  context.fillRect(0, 0, 1, 1);
  for (const color of layers.reverse()) {
    context.fillStyle = color;
    context.fillRect(0, 0, 1, 1);
  }
  const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
  return `rgb(${r}, ${g}, ${b})`;
}

/** Portalled fades must obey the same rounded overflow clips as the content. */
function roundedScrollClips(host: HTMLElement) {
  const clips: string[] = [];
  for (let node: HTMLElement | null = host; node; node = node.parentElement) {
    const style = getComputedStyle(node);
    if (node !== host && !/(auto|scroll|hidden|clip)/.test(`${style.overflowX} ${style.overflowY}`)) continue;
    const corners = [style.borderTopLeftRadius, style.borderTopRightRadius, style.borderBottomRightRadius, style.borderBottomLeftRadius]
      .map(value => value.split(/\s+/));
    if (!corners.some(parts => parts.some(value => parseFloat(value) > 0))) continue;
    const rect = node.getBoundingClientRect();
    // Overflow clips at the padding edge, inside the border. Using the outer
    // curve lets a portalled fade paint over rounded input borders.
    const top = parseFloat(style.borderTopWidth) || 0;
    const right = parseFloat(style.borderRightWidth) || 0;
    const bottom = parseFloat(style.borderBottomWidth) || 0;
    const left = parseFloat(style.borderLeftWidth) || 0;
    const length = (value: string, size: number) => value.endsWith("%") ? parseFloat(value) * size / 100 : parseFloat(value) || 0;
    const xs = corners.map(parts => length(parts[0], rect.width));
    const ys = corners.map(parts => length(parts[1] || parts[0], rect.height));
    const scale = Math.min(1, rect.width / (xs[0] + xs[1] || 1), rect.width / (xs[2] + xs[3] || 1),
      rect.height / (ys[0] + ys[3] || 1), rect.height / (ys[1] + ys[2] || 1));
    const horizontalBorders = [left, right, right, left];
    const verticalBorders = [top, top, bottom, bottom];
    const radii = `${xs.map((r, i) => `${Math.max(0, r * scale - horizontalBorders[i])}px`).join(" ")} / ${ys.map((r, i) => `${Math.max(0, r * scale - verticalBorders[i])}px`).join(" ")}`;
    clips.push(`inset(${rect.top + top}px calc(100% - ${rect.right - right}px) calc(100% - ${rect.bottom - bottom}px) ${rect.left + left}px round ${radii})`);
  }
  return clips;
}

// Keep overlays in their own page/dialog/menu stacking context. A global
// layer cannot sit above local content and below floating siblings.
const scrollSurfaceSelector = ".select-menu, .chat-model-menu, .floating-tooltip, .modal, .downloads-popover, .catalog-action-menu, .agent-session-menu, .agent-sessions, .manual-sidebar, .workspace-sidebar, .content, .remote-chat-app";
function scrollSurface(host: HTMLElement) {
  return host.closest<HTMLElement>(scrollSurfaceSelector) || document.body;
}

function alignOverlayViewport(layer: HTMLDivElement) {
  const viewport = layer.firstElementChild as HTMLElement | null;
  if (!viewport) return;
  const rect = layer.getBoundingClientRect();
  // Backdrop filters and page transitions can establish a fixed containing
  // block. Convert our viewport geometry into that block, including its scale.
  const style = getComputedStyle(layer);
  const sx = rect.width / (parseFloat(style.width) || layer.offsetWidth) || 1;
  const sy = rect.height / (parseFloat(style.height) || layer.offsetHeight) || 1;
  viewport.style.width = `${innerWidth}px`;
  viewport.style.height = `${innerHeight}px`;
  viewport.style.transform = `matrix(${1 / sx}, 0, 0, ${1 / sy}, ${-rect.left / sx}, ${-rect.top / sy})`;
}

function OverlaySurface({ surface, fades = [], register, children, layerClass = "scroll-edge-layer" }: {
  surface: HTMLElement;
  fades?: ScrollFade[];
  children?: ReactNode;
  layerClass?: string;
  register: (surface: HTMLElement, layer: HTMLDivElement | null) => void;
}) {
  const layer = useRef<HTMLDivElement | null>(null);
  const attach = useCallback((element: HTMLDivElement | null) => {
    layer.current = element;
    register(surface, element);
  }, [surface, register]);
  useLayoutEffect(() => { if (layer.current) alignOverlayViewport(layer.current); });
  return createPortal(<div ref={attach} className={`captured-scrollbar-layer ${layerClass}`} style={{maxWidth: "none", margin: 0}} aria-hidden={layerClass === "scroll-edge-layer" ? true : undefined}>
    <div className="scroll-edge-viewport">
      {children}
      {fades.map(fade => fade.clips.reduceRight<ReactNode>((child, clipPath, index) =>
        <div key={`${fade.id}-clip-${index}`} className="scroll-edge-clip" style={{clipPath}}>{child}</div>,
        <div key={fade.id} className="scroll-edge-fade" data-scroll-fade={fade.id}
          style={{top:fade.top, left:fade.left, width:fade.width, height:fade.height,
            background:`linear-gradient(to ${fade.direction}, ${fade.color}, transparent)`}} />))}
    </div>
  </div>, surface);
}

/** Overlay scrollbars follow input activity, independently of geometry updates. */
function AutoScrollbar({ dragging, className, children, ...props }: HTMLAttributes<HTMLDivElement> & {
  track: ScrollTrack; dragging: boolean;
}) {
  const {track, ...attributes} = props;
  const [visible, setVisible] = useState(false);
  const timer = useRef(0);
  const held = useRef({hover: false, focus: false, dragging});
  held.current.dragging = dragging;
  const clear = useCallback(() => window.clearTimeout(timer.current), []);
  const hideLater = useCallback(() => {
    clear();
    if (held.current.hover || held.current.focus || held.current.dragging) return;
    timer.current = window.setTimeout(() => setVisible(false), 1000);
  }, [clear]);
  const reveal = useCallback(() => { setVisible(true); hideLater(); }, [hideLater]);
  useEffect(() => {
    track.host.addEventListener("scroll", reveal, {passive: true});
    const leaveWindow = () => { held.current.hover = false; hideLater(); };
    window.addEventListener("blur", leaveWindow);
    return () => {
      track.host.removeEventListener("scroll", reveal);
      window.removeEventListener("blur", leaveWindow); clear();
    };
  }, [track.host, reveal, clear]);
  useEffect(() => {
    if (dragging) { clear(); setVisible(true); }
    else hideLater();
  }, [dragging, clear, hideLater]);
  return <div {...attributes} className={`${className}${visible || dragging ? " is-visible" : ""}`}
    onPointerEnter={event => {
      if (event.pointerType === "touch") return;
      held.current.hover = true; clear(); setVisible(true);
    }}
    onPointerLeave={event => {
      if (event.pointerType === "touch") return;
      held.current.hover = false; hideLater();
    }}
    onFocus={() => { held.current.focus = true; clear(); setVisible(true); }}
    onBlur={() => { held.current.focus = false; hideLater(); }}>
    {children}
  </div>;
}

interface DragState {
  id: string;
  pointerId: number;
  startPointer: number;
  startOffset: number;
  metrics: ScrollbarMetrics;
  native?: boolean;
  nativeReady?: boolean;
}

/** Portalled thumb hit targets still belong to the menu/list they control. */
export function scrollbarControlsTarget(
  target: EventTarget | null,
  owner: Element | null
) {
  if (!(target instanceof Element) || !owner) return false;
  const id = target
    .closest('[role="scrollbar"]')
    ?.getAttribute("aria-controls");
  const host = id ? document.getElementById(id) : null;
  return !!host && (owner === host || owner.contains(host));
}

function sameTracks(before: ScrollTrack[], after: ScrollTrack[]) {
  return (
    before.length === after.length &&
    before.every((track, index) => {
      const next = after[index];
      return (
        track.id === next.id &&
        track.surface === next.surface &&
        track.top === next.top &&
        track.left === next.left &&
        track.offset === next.offset &&
        track.metrics.trackLength === next.metrics.trackLength &&
        track.metrics.thumbLength === next.metrics.thumbLength &&
        track.metrics.thumbOffset === next.metrics.thumbOffset &&
        track.metrics.maxScroll === next.metrics.maxScroll
      );
    })
  );
}

function innerBounds(host: HTMLElement, precise: boolean) {
  const rect = host.getBoundingClientRect();
  if (precise) {
    const style = getComputedStyle(host);
    const top = parseFloat(style.borderTopWidth) || 0;
    const right = parseFloat(style.borderRightWidth) || 0;
    const bottom = parseFloat(style.borderBottomWidth) || 0;
    const left = parseFloat(style.borderLeftWidth) || 0;
    // clientWidth/Height round to CSS pixels. Use the actual padding edge for
    // paint, retaining any native scrollbar gutter rather than painting over it.
    const gutterX = Math.max(0, host.offsetWidth - host.clientWidth - Math.round(left + right));
    const gutterY = Math.max(0, host.offsetHeight - host.clientHeight - Math.round(top + bottom));
    return { top: rect.top + top, left: rect.left + left,
      right: rect.right - right - gutterX, bottom: rect.bottom - bottom - gutterY };
  }
  return { top: rect.top + host.clientTop, left: rect.left + host.clientLeft,
    right: rect.left + host.clientLeft + host.clientWidth,
    bottom: rect.top + host.clientTop + host.clientHeight };
}

function visibleBounds(host: HTMLElement, precise = false, clipToViewport = true) {
  const inner = innerBounds(host, precise);
  const bounds = clipToViewport ? {
    top: Math.max(0, inner.top),
    left: Math.max(0, inner.left),
    right: Math.min(innerWidth, inner.right),
    bottom: Math.min(innerHeight, inner.bottom),
  } : { ...inner };
  // A portalled thumb must respect the clipping of nested panels and modals.
  for (let parent = host.parentElement; parent; parent = parent.parentElement) {
    const style = getComputedStyle(parent);
    const parentBounds = innerBounds(parent, precise);
    if (/(auto|scroll|hidden|clip)/.test(style.overflowY)) {
      bounds.top = Math.max(bounds.top, parentBounds.top);
      bounds.bottom = Math.min(
        bounds.bottom,
        parentBounds.bottom
      );
    }
    if (/(auto|scroll|hidden|clip)/.test(style.overflowX)) {
      bounds.left = Math.max(bounds.left, parentBounds.left);
      bounds.right = Math.min(
        bounds.right,
        parentBounds.right
      );
    }
  }
  return bounds;
}

/**
 * Native wheel, touch, selection and keyboard scrolling stay on the real element.
 * Only scrollbar hit targets are replaced, so pointer capture owns a thumb drag
 * until release instead of cancelling it when the pointer leaves the window.
 */
export function CapturedScrollbars({ showScrollbars = true }: {showScrollbars?: boolean} = {}) {
  const [fades, setFades] = useState<ScrollFade[]>([]);
  const [tracks, setTracks] = useState<ScrollTrack[]>([]);
  const fadeLayers = useRef(new Map<HTMLElement, HTMLDivElement>());
  const trackLayers = useRef(new Map<HTMLElement, HTMLDivElement>());
  const surfaceIds = useRef(new WeakMap<HTMLElement, number>());
  const surfaceSequence = useRef(0);
  const registerFadeLayer = useCallback((surface: HTMLElement, layer: HTMLDivElement | null) => {
    if (layer) { fadeLayers.current.set(surface, layer); alignOverlayViewport(layer); }
    else fadeLayers.current.delete(surface);
  }, []);
  const registerTrackLayer = useCallback((surface: HTMLElement, layer: HTMLDivElement | null) => {
    if (layer) { trackLayers.current.set(surface, layer); alignOverlayViewport(layer); }
    else trackLayers.current.delete(surface);
  }, []);
  const drag = useRef<DragState | null>(null);
  const stopNative = useRef<(() => void) | null>(null);
  const [draggedId, setDraggedId] = useState<string | null>(null);
  useEffect(() => {
    let disposed = false;
    let frame = 0;
    let resizeTimer = 0;
    const pendingRoots = new Set<Element>([document.body]);
    let sequence = 0;
    const hosts = new Map<HTMLElement, string>();
    const surfaceColors = new Map<HTMLElement, string>();
    const disclosureRegions = new Set<HTMLElement>();
    const movingSurfaces = new Map<Element, Set<string>>();
    const generatedIds = new Set<HTMLElement>();
    // ResizeObserver runs after layout and before paint. Deferring its geometry
    // to another frame leaves the overlay at the old bounds during live resize.
    const resize = new ResizeObserver(() => {
      // Keep existing overlays aligned in this delivery frame. Registering
      // hosts or flushing React here can resize an observed dialog again;
      // WebKit cannot deliver that shallower target twice in one resize loop.
      synchronizeGeometry(false, false);
      schedule();
    });

    function discoverHosts() {
      for (const region of disclosureRegions) {
        if (!region.isConnected) {
          resize.unobserve(region);
          disclosureRegions.delete(region);
        }
      }
      for (const [host] of hosts) {
        if (!host.isConnected) {
          resize.unobserve(host);
          host.removeAttribute("data-captured-scroll");
        host.removeAttribute("data-scroll-edges");
          if (generatedIds.delete(host)) host.removeAttribute("id");
          hosts.delete(host);
          surfaceColors.delete(host);
        }
      }
      // Discover only newly added/changed subtrees. Streaming text updates merely
      // remeasure existing scroll hosts, rather than scanning the entire app.
      const roots = [...pendingRoots].filter(
        (root, index, all) =>
          !all.some((other, i) => i !== index && other.contains(root))
      );
      pendingRoots.clear();
      for (const root of roots) {
        for (const node of [root, ...root.querySelectorAll("*")]) {
          if (!(node instanceof HTMLElement)) continue;
          const host = node;
          if (
            host.closest(".captured-scrollbar-layer, [data-native-scrollbar]")
          )
            continue;
          // The scroll host can keep its intrinsic height while its animated
          // disclosure clips it. Observe that clip as well to keep tracks aligned.
          if (host.matches(".disclosure-region") && !disclosureRegions.has(host)) {
            disclosureRegions.add(host);
            resize.observe(host);
          }
          const style = getComputedStyle(host);
          const scrollable = /(auto|scroll)/.test(
            `${style.overflowX} ${style.overflowY}`
          );
          if (hosts.has(host)) {
            if (!scrollable) {
              resize.unobserve(host);
              host.removeAttribute("data-captured-scroll");
              host.removeAttribute("data-scroll-edges");
              if (generatedIds.delete(host)) host.removeAttribute("id");
              hosts.delete(host);
              surfaceColors.delete(host);
            }
            continue;
          }
          if (!scrollable) continue;
          const id = `captured-scroll-${++sequence}`;
          hosts.set(host, id);
          if (!host.id) {
            host.id = id;
            generatedIds.add(host);
          }
          if (showScrollbars) host.setAttribute("data-captured-scroll", "");
          resize.observe(host);
        }
      }
    }
    function update(discover = true, publish = true) {
      frame = 0;
      if (disposed) return;
      if (discover) discoverHosts();
      const next: ScrollTrack[] = [];
      const nextFades: ScrollFade[] = [];
      const modal = [...document.querySelectorAll('[aria-modal="true"]')].at(
        -1
      );
      const floating = [
        ...document.querySelectorAll<HTMLElement>(
          "[role=dialog], [role=menu], [role=listbox], .select-menu, .chat-model-menu, .floating-tooltip, .toast-stack, .settings-save-bar, .remote-chat-session-status, .remote-chat-floating-controls > .button, .agent-scroll-bottom.is-visible"
        ),
      ]
        .filter(
          (element) =>
            element.getClientRects().length > 0 &&
            getComputedStyle(element).visibility === "visible"
        )
        .map((element) => ({
          element,
          rect: element.getBoundingClientRect(),
        }))
        // Empty floating containers do not occlude scrollbar hit targets.
        .filter(({rect}) => rect.width > 0 && rect.height > 0);
      for (const [host, id] of hosts) {
        if (host.closest('[inert], [aria-hidden="true"]')) continue;
        if (
          !host.isConnected ||
          host.clientWidth < 12 ||
          host.clientHeight < 12
        )
          continue;
        const bounds = visibleBounds(host);
        if (bounds.right - bounds.left < 12 || bounds.bottom - bounds.top < 12)
          continue;
        const style = getComputedStyle(host);
        if (style.visibility !== "visible") continue;
        const vertical =
          /(auto|scroll)/.test(style.overflowY) &&
          host.scrollHeight > host.clientHeight + 1;
        const horizontal =
          /(auto|scroll)/.test(style.overflowX) &&
          host.scrollWidth > host.clientWidth + 1;
        // Fade only the edges that still hide content. Sharing this geometry
        // pass keeps streaming, resized menus and nested scroll areas in sync.
        const edges: string[] = [];
        const maxY = host.scrollHeight - host.clientHeight;
        const maxX = host.scrollWidth - host.clientWidth;
        const x = style.direction === "rtl" ? maxX + host.scrollLeft : host.scrollLeft;
        if (vertical && host.scrollTop > 1) edges.push("top");
        if (vertical && maxY - host.scrollTop > 1) edges.push("bottom");
        if (horizontal && x > 1) edges.push("left");
        if (horizontal && maxX - x > 1) edges.push("right");
        const value = edges.join(" ");
        if (value) {
          if (host.getAttribute("data-scroll-edges") !== value) host.setAttribute("data-scroll-edges", value);
        } else host.removeAttribute("data-scroll-edges");
        if (edges.length) {
          const surface = scrollSurface(host);
          // Mobile focus/overscroll can move the chat's real top above the
          // screen. Its fade must leave with it, not relocate to viewport y=0.
          const fadeBounds = visibleBounds(host, true, !surface.closest(".remote-chat-app"));
          let color = surfaceColors.get(host);
          if (!color) { color = scrollSurfaceColor(host); surfaceColors.set(host, color); }
          const clips = roundedScrollClips(host);
          const width = fadeBounds.right - fadeBounds.left;
          const height = fadeBounds.bottom - fadeBounds.top;
          const ySize = Math.min(18, height / 4);
          const xSize = Math.min(18, width / 4);
          for (const edge of edges) {
            const y = edge === "top" || edge === "bottom";
            nextFades.push({id:`${id}-${edge}`, color, clips, surface,
              top:edge === "bottom" ? fadeBounds.bottom - ySize : fadeBounds.top,
              left:edge === "right" ? fadeBounds.right - xSize : fadeBounds.left,
              width:y ? width : xSize, height:y ? ySize : height,
              direction:({top:"bottom", bottom:"top", left:"right", right:"left"})[edge]!,
            });
          }
        }
        if (!showScrollbars || (modal && !modal.contains(host) &&
          !host.matches(".select-menu, .chat-model-menu, .floating-tooltip"))) continue;
        if (vertical) {
          next.push({
            id: `${id}-y`,
            host,
            surface: scrollSurface(host),
            axis: "vertical",
            top: bounds.top + 3,
            left: bounds.right - 11,
            metrics: scrollbarMetrics(
              bounds.bottom - bounds.top - (horizontal ? 14 : 6),
              host.clientHeight,
              host.scrollHeight,
              host.scrollTop
            ),
            offset: host.scrollTop,
          });
        }
        if (horizontal) {
          next.push({
            id: `${id}-x`,
            host,
            surface: scrollSurface(host),
            axis: "horizontal",
            top: bounds.bottom - 11,
            left: bounds.left + 3,
            metrics: scrollbarMetrics(
              bounds.right - bounds.left - (vertical ? 14 : 6),
              host.clientWidth,
              host.scrollWidth,
              host.scrollLeft
            ),
            offset: host.scrollLeft,
          });
        }
      }
      // Local layers already sit behind popups: keep the uncovered portion
      // visible and interactive. Only the body fallback needs suppression.
      const unobscured = next.filter((track) => {
        if (track.surface !== document.body) return true;
        const right =
          track.left +
          (track.axis === "vertical" ? 9 : track.metrics.trackLength);
        const bottom =
          track.top +
          (track.axis === "vertical" ? track.metrics.trackLength : 9);
        return !floating.some(
          ({ element, rect }) =>
            !element.contains(track.host) &&
            track.left < rect.right + 3 &&
            right > rect.left - 3 &&
            track.top < rect.bottom + 3 &&
            bottom > rect.top - 3
        );
      });
      // Floating controls are painted above this surface-local layer; their
      // presence must not remove any part of a scroll edge.
      for (const layer of [...fadeLayers.current.values(), ...trackLayers.current.values()]) alignOverlayViewport(layer);
      if (!publish) {
        // ResizeObserver must never flush unrelated pending React updates:
        // those can resize an observed dialog again during delivery. Paint
        // existing overlay geometry now, then reconcile membership next frame.
        const measuredFades = new Map(nextFades.map(fade => [fade.id, fade]));
        for (const layer of fadeLayers.current.values()) {
          for (const element of layer.querySelectorAll<HTMLElement>("[data-scroll-fade]")) {
            const fade = measuredFades.get(element.dataset.scrollFade || "");
            element.style.display = fade ? "" : "none";
            if (!fade) continue;
            Object.assign(element.style, {top:`${fade.top}px`, left:`${fade.left}px`, width:`${fade.width}px`, height:`${fade.height}px`,
              background:`linear-gradient(to ${fade.direction}, ${fade.color}, transparent)`});
            let clip = element.parentElement;
            let index = fade.clips.length - 1;
            while (clip?.classList.contains("scroll-edge-clip")) {
              clip.style.clipPath = index >= 0 ? fade.clips[index--] : "none";
              clip = clip.parentElement;
            }
          }
        }
        const measuredTracks = new Map(unobscured.map(track => [track.id, track]));
        for (const layer of trackLayers.current.values()) {
          for (const element of layer.querySelectorAll<HTMLElement>("[data-scroll-track]")) {
            const track = measuredTracks.get(element.dataset.scrollTrack || "");
            element.style.display = track ? "" : "none";
            if (!track) continue;
            const size = track.axis === "vertical" ? "height" : "width";
            element.style.top = `${track.top}px`;
            element.style.left = `${track.left}px`;
            element.style[size] = `${track.metrics.trackLength}px`;
            const thumb = element.querySelector<HTMLElement>(".captured-scrollbar-thumb");
            if (thumb) {
              thumb.style[size] = `${track.metrics.thumbLength}px`;
              thumb.style.transform = `${track.axis === "vertical" ? "translateY" : "translateX"}(${track.metrics.thumbOffset}px)`;
            }
          }
        }
      } else {
        setFades(before => before.length === nextFades.length && before.every((fade, i) => {
          const next = nextFades[i];
          return fade.id === next.id && fade.surface === next.surface && fade.top === next.top && fade.left === next.left &&
            fade.width === next.width && fade.height === next.height && fade.color === next.color &&
            fade.clips.length === next.clips.length && fade.clips.every((clip, index) => clip === next.clips[index]);
        }) ? before : nextFades);
        setTracks((before) =>
          sameTracks(before, unobscured) ? before : unobscured
        );
      }
      for (const surface of movingSurfaces.keys()) if (!surface.isConnected) movingSurfaces.delete(surface);
      if (movingSurfaces.size) schedule();
    }
    function synchronizeGeometry(discover = true, publish = true) {
      if (disposed) return;
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
      // Ordinary event frames publish the full overlay tree. Resize delivery
      // paints existing geometry without flushing React's unrelated work.
      if (publish) flushSync(() => update(discover));
      else update(discover, false);
    }
    function schedule() {
      if (!frame) frame = requestAnimationFrame(() => synchronizeGeometry());
    }
    const geometry = () => schedule();
    const appearanceChanged = () => {
      surfaceColors.clear();
      pendingRoots.add(document.body);
      schedule();
    };
    const geometryProperties = new Set(["transform", "translate", "scale", "rotate", "top", "right", "bottom", "left", "inset", "offsetPath", "offsetDistance"]);
    const containsScrollSurface = (element: Element) =>
      !element.closest(".captured-scrollbar-layer") && (
        element.matches(scrollSurfaceSelector) || !!element.querySelector(scrollSurfaceSelector) ||
        [...hosts.keys()].some(host => element === host || element.contains(host))
      );
    const surfaceMotion = (event: AnimationEvent | TransitionEvent) => {
      const element = event.target;
      if (!(element instanceof Element)) return;
      const animation = "animationName" in event;
      const name = animation ? event.animationName : event.propertyName;
      const key = `${animation ? "animation" : "transition"}:${name}`;
      const starting = event.type === "animationstart" || event.type === "transitionrun";
      if (starting) {
        if (!containsScrollSurface(element)) return;
        const changesGeometry = animation ? element.getAnimations().some(item =>
          "animationName" in item && item.animationName === name &&
          item.effect instanceof KeyframeEffect && item.effect.getKeyframes().some(frame =>
            Object.keys(frame).some(property => geometryProperties.has(property))))
          : geometryProperties.has(name);
        if (!changesGeometry) return;
        const motions = movingSurfaces.get(element) || new Set<string>();
        motions.add(key);
        movingSurfaces.set(element, motions);
      } else {
        const motions = movingSurfaces.get(element);
        const tracked = motions?.delete(key);
        if (!motions?.size) movingSurfaces.delete(element);
        if (!tracked && (!containsScrollSurface(element) || (!animation && !geometryProperties.has(name)))) return;
      }
      // A transform becoming `none` changes the containing block of fixed
      // overlays. Reconcile in this event's delivery frame, including the end
      // frame, rather than leaving a stale counter-transform until another poll.
      synchronizeGeometry();
    };
    const resized = () => {
      synchronizeGeometry();
      window.clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(() => {
        pendingRoots.add(document.body);
        schedule();
      }, 120);
    };
    const mutations = new MutationObserver((records) => {
      let changed = false;
      for (const record of records) {
        if (
          record.target instanceof Element &&
          record.target.closest(".captured-scrollbar-layer")
        )
          continue;
        changed = true;
        if (record.type === "attributes") surfaceColors.clear();
        if (record.type === "attributes" && record.target instanceof Element)
          pendingRoots.add(record.target);
        for (const node of record.addedNodes) {
          if (
            node instanceof Element &&
            !node.matches(".captured-scrollbar-layer")
          )
            pendingRoots.add(node);
        }
      }
      if (changed) schedule();
    });
    mutations.observe(document.body, {
      childList: true,
      characterData: true,
      subtree: true,
      attributes: true,
      attributeFilter: [
        "class", "style", "open", "inert", "aria-hidden", "data-expanded",
      ],
    });
    document.addEventListener("scroll", geometry, true);
    document.addEventListener("load", geometry, true);
    document.addEventListener("input", geometry, true);
    document.addEventListener("animationstart", surfaceMotion, true);
    document.addEventListener("animationend", surfaceMotion, true);
    document.addEventListener("animationcancel", surfaceMotion, true);
    document.addEventListener("transitionrun", surfaceMotion, true);
    document.addEventListener("transitionend", surfaceMotion, true);
    document.addEventListener("transitioncancel", surfaceMotion, true);
    window.addEventListener("resize", resized);
    window.addEventListener("hstudio-theme-changed", appearanceChanged);
    resize.observe(document.documentElement);
    schedule();
    return () => {
      disposed = true;
      stopNative.current?.();
      cancelAnimationFrame(frame);
      resize.disconnect();
      mutations.disconnect();
      document.removeEventListener("scroll", geometry, true);
      document.removeEventListener("load", geometry, true);
      document.removeEventListener("input", geometry, true);
      document.removeEventListener("animationstart", surfaceMotion, true);
      document.removeEventListener("animationend", surfaceMotion, true);
      document.removeEventListener("animationcancel", surfaceMotion, true);
      document.removeEventListener("transitionrun", surfaceMotion, true);
      document.removeEventListener("transitionend", surfaceMotion, true);
      document.removeEventListener("transitioncancel", surfaceMotion, true);
      window.removeEventListener("resize", resized);
      window.removeEventListener("hstudio-theme-changed", appearanceChanged);
      window.clearTimeout(resizeTimer);
      for (const host of hosts.keys()) {
        host.removeAttribute("data-captured-scroll");
        host.removeAttribute("data-scroll-edges");
        if (generatedIds.has(host)) host.removeAttribute("id");
      }
      document.documentElement.classList.remove("scrollbar-dragging");
    };
  }, [showScrollbars]);

  const maxOffset = (track: ScrollTrack) => Math.max(0, track.axis === "vertical"
    ? track.host.scrollHeight - track.host.clientHeight
    : track.host.scrollWidth - track.host.clientWidth);
  const setOffset = (track: ScrollTrack, value: number) => {
    const current = track.axis === "vertical" ? track.host.scrollTop : track.host.scrollLeft;
    const maximum = maxOffset(track);
    // RTL elements use negative native horizontal offsets. Preserve those
    // coordinates for keyboard input rather than clamping them to the origin.
    const rtl = track.axis === "horizontal" && getComputedStyle(track.host).direction === "rtl";
    const target = rtl ? Math.max(-maximum, Math.min(0, value)) : Math.max(0, Math.min(maximum, value));
    if (Math.abs(target - current) > 0.5 || maximum - target <= 0.5) track.host.dispatchEvent(new CustomEvent("hstudio-scroll-intent", {
      detail: {axis: track.axis, direction: target < current - 0.5 ? "backward" : "forward", offset: target, maximum},
    }));
    if (track.axis === "vertical") track.host.scrollTop = target;
    else track.host.scrollLeft = target;
  };
  const coordinate = (track: ScrollTrack, event: PointerEvent) =>
    track.axis === "vertical" ? event.clientY : event.clientX;
  const finish = () => {
    stopNative.current?.();
    stopNative.current = null;
    drag.current = null;
    setDraggedId(null);
    document.documentElement.classList.remove("scrollbar-dragging");
  };
  const begin = (track: ScrollTrack, event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const startPointer = coordinate(track, event);
    let startOffset = track.axis === "vertical" ? track.host.scrollTop : track.host.scrollLeft;
    const metrics = scrollbarMetrics(track.metrics.trackLength,
      track.axis === "vertical" ? track.host.clientHeight : track.host.clientWidth,
      track.axis === "vertical" ? track.host.scrollHeight : track.host.scrollWidth, startOffset);
    if (!(event.target as HTMLElement).closest(".captured-scrollbar-thumb")) {
      const pointerOnTrack =
        startPointer - (track.axis === "vertical" ? track.top : track.left);
      startOffset = draggedScrollOffset(
        0,
        pointerOnTrack - metrics.thumbLength / 2,
        metrics
      );
      setOffset(track, startOffset);
    }
    stopNative.current?.();
    const captureTarget = event.currentTarget;
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      /* Native sampling also works without WebView capture. */
    }
    drag.current = {
      id: track.id,
      pointerId: event.pointerId,
      startPointer,
      startOffset,
      metrics,
    };
    const active = drag.current;
    if (isNative() && event.pointerType === "mouse") {
      active.native = true;
      let anchor: { pointer: number; offset: number; metrics: ScrollbarMetrics } | null = null;
      const ratio = window.devicePixelRatio || 1;
      stopNative.current = watchScrollPointer(
        () => invoke<NativePointerSample>("get_scroll_pointer"),
        (sample) => {
          if (drag.current !== active) return;
          const point =
            (track.axis === "vertical" ? sample.y : sample.x) /
            (sample.physical ? ratio : 1);
          if (!anchor) {
            const offset = track.axis === "vertical" ? track.host.scrollTop : track.host.scrollLeft;
            anchor = {
              pointer: point,
              offset,
              metrics: scrollbarMetrics(track.metrics.trackLength,
                track.axis === "vertical" ? track.host.clientHeight : track.host.clientWidth,
                track.axis === "vertical" ? track.host.scrollHeight : track.host.scrollWidth, offset),
            };
            active.nativeReady = true;
          } else
            setOffset(
              track,
              draggedScrollOffset(
                anchor.offset,
                point - anchor.pointer,
                anchor.metrics,
                maxOffset(track)
              )
            );
        },
        finish,
        () => {
          if (drag.current === active) {
            active.native = false;
            active.nativeReady = false;
            if (!captureTarget.hasPointerCapture(active.pointerId)) finish();
          }
        }
      );
    }
    setDraggedId(track.id);
    document.documentElement.classList.add("scrollbar-dragging");
  };
  const move = (track: ScrollTrack, event: PointerEvent<HTMLDivElement>) => {
    const active = drag.current;
    if (
      active?.id !== track.id ||
      active.pointerId !== event.pointerId ||
      active.nativeReady
    )
      return;
    setOffset(
      track,
      draggedScrollOffset(
        active.startOffset,
        coordinate(track, event) - active.startPointer,
        active.metrics,
        maxOffset(track)
      )
    );
  };
  const key = (track: ScrollTrack, event: KeyboardEvent<HTMLDivElement>) => {
    let value = track.axis === "vertical" ? track.host.scrollTop : track.host.scrollLeft;
    const page =
      track.axis === "vertical"
        ? track.host.clientHeight
        : track.host.clientWidth;
    const negative = track.axis === "vertical" ? "ArrowUp" : "ArrowLeft";
    const positive = track.axis === "vertical" ? "ArrowDown" : "ArrowRight";
    if (event.key === negative) value -= 40;
    else if (event.key === positive) value += 40;
    else if (event.key === "PageUp") value -= page * 0.9;
    else if (event.key === "PageDown" || event.key === " ")
      value += page * (event.shiftKey ? -0.9 : 0.9);
    else if (event.key === "Home") value = 0;
    else if (event.key === "End") value = maxOffset(track);
    else return;
    event.preventDefault();
    setOffset(track, value);
  };

  useEffect(() => {
    if (draggedId && !tracks.some((track) => track.id === draggedId)) finish();
  }, [tracks, draggedId]);

  if (typeof document === "undefined") return null;
  const groups = new Map<HTMLElement, ScrollFade[]>();
  for (const fade of fades) {
    if (!surfaceIds.current.has(fade.surface)) surfaceIds.current.set(fade.surface, ++surfaceSequence.current);
    const group = groups.get(fade.surface) || [];
    group.push(fade);
    groups.set(fade.surface, group);
  }
  const trackGroups = new Map<HTMLElement, ScrollTrack[]>();
  for (const track of tracks) {
    if (!surfaceIds.current.has(track.surface)) surfaceIds.current.set(track.surface, ++surfaceSequence.current);
    const group = trackGroups.get(track.surface) || [];
    group.push(track); trackGroups.set(track.surface, group);
  }
  return <>
    {[...groups].map(([surface, group]) => <OverlaySurface key={surfaceIds.current.get(surface)}
      surface={surface} fades={group} register={registerFadeLayer} />)}
    {[...trackGroups].map(([surface, group]) => <OverlaySurface key={`tracks-${surfaceIds.current.get(surface)}`}
      surface={surface} register={registerTrackLayer}
      layerClass={`scroll-track-layer${surface === document.body ? " is-global" : ""}`}>
      {group.map((track) => (
        <AutoScrollbar track={track} dragging={draggedId === track.id}
          key={track.id}
          data-scroll-track={track.id}
          className={`captured-scrollbar ${track.axis}${
            draggedId === track.id ? " is-dragging" : ""
          }`}
          style={{
            top: track.top,
            left: track.left,
            [track.axis === "vertical" ? "height" : "width"]:
              track.metrics.trackLength,
          }}
          role="scrollbar"
          aria-orientation={track.axis}
          aria-controls={track.host.id}
          aria-valuemin={0}
          aria-valuemax={Math.round(track.metrics.maxScroll)}
          aria-valuenow={Math.round(track.offset)}
          aria-label={
            track.axis === "vertical"
              ? "Scroll vertically"
              : "Scroll horizontally"
          }
          tabIndex={track.host.closest('[aria-modal="true"]') ? -1 : 0}
          onPointerDown={(event) => begin(track, event)}
          onPointerMove={(event) => move(track, event)}
          onPointerUp={finish}
          onPointerCancel={() => {
            if (!drag.current?.native) finish();
          }}
          onLostPointerCapture={() => {
            if (!drag.current?.native) finish();
          }}
          onKeyDown={(event) => key(track, event)}
          onWheel={(event) => {
            if (event.ctrlKey) return;
            const unit =
              event.deltaMode === 1
                ? 16
                : event.deltaMode === 2
                ? track.host.clientHeight
                : 1;
            const horizontal = track.axis === "horizontal" || event.shiftKey;
            track.host.scrollBy({
              top: horizontal ? 0 : event.deltaY * unit,
              left: (event.deltaX || (horizontal ? event.deltaY : 0)) * unit,
              behavior: "instant",
            });
          }}
        >
          <div
            className="captured-scrollbar-thumb"
            style={{
              [track.axis === "vertical" ? "height" : "width"]:
                track.metrics.thumbLength,
              transform: `${
                track.axis === "vertical" ? "translateY" : "translateX"
              }(${track.metrics.thumbOffset}px)`,
            }}
          />
        </AutoScrollbar>
      ))}
    </OverlaySurface>)}</>;
}
