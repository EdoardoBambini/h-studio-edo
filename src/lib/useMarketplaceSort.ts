import {useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type RefObject} from "react";

type Item = {id: string; top: number; height: number};
type Gesture = {id: string; from: number; to: number; node: HTMLElement; items: Item[]; pointer: number | null; startY: number; y: number; started: boolean; scroll: HTMLElement | null; scrollTop: number; gap: number};
type Preview = {id: string; from: number; to: number; offset: number; space: number};
const interactive = "button,input,textarea,select,a,[role=button],[role=switch]";

/** Internal sorting uses pointer capture, independently of the native file-drop handler. */
export function useMarketplaceSort({disabled, active, onMove}: {disabled: boolean; active: RefObject<boolean>; onMove: (id: string, index: number) => void}) {
  const gesture = useRef<Gesture | null>(null), frame = useRef(0), commit = useRef(onMove);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [announcement, setAnnouncement] = useState("");
  commit.current = onMove;
  const finish = useRef<(save: boolean, render?: boolean) => void>(() => {});
  finish.current = (save, render = true) => {
    const current = gesture.current;
    if (!current) return;
    gesture.current = null; active.current = false;
    cancelAnimationFrame(frame.current);
    if (current.pointer != null && current.node.hasPointerCapture(current.pointer)) current.node.releasePointerCapture(current.pointer);
    if (render) setPreview(null);
    if (save && current.started && current.from !== current.to) {if (render) setAnnouncement("");commit.current(current.id, current.to);}
    else if (render && current.started) setAnnouncement(save ? "Order unchanged." : "Reordering cancelled.");
  };
  const start = (node: HTMLElement, id: string, pointer: number | null, y: number) => {
    const list = node.closest<HTMLElement>(".marketplace-source-list");
    if (!list) return;
    const items = [...list.querySelectorAll<HTMLElement>("[data-sort-id]")].map(item => {
      const box = item.getBoundingClientRect();return {id: item.dataset.sortId!, top: box.top, height: box.height};
    });
    const from = items.findIndex(item => item.id === id);
    if (from < 0) return;
    let scroll: HTMLElement | null = list.parentElement;
    while (scroll && !(scroll.scrollHeight > scroll.clientHeight && /auto|scroll/.test(getComputedStyle(scroll).overflowY))) scroll = scroll.parentElement;
    gesture.current = {id, from, to: from, node, items, pointer, startY: y, y, started: pointer == null, scroll, scrollTop: scroll?.scrollTop || 0, gap: parseFloat(getComputedStyle(list).rowGap) || 0};
    active.current = true;
    setAnnouncement("");
    node.focus({preventScroll: true});
    if (pointer != null) node.setPointerCapture(pointer);
    else {setPreview({id,from,to:from,offset:0,space:items[from].height + gesture.current.gap});setAnnouncement("Marketplace selected. Use the arrow keys to move, Enter to drop, or Escape to cancel.");}
  };
  const draw = () => {
    const current = gesture.current;
    if (!current || current.pointer == null || !current.started) return;
    const {scroll} = current;
    if (scroll) {
      const box = scroll.getBoundingClientRect(), edge = 40;
      const distance = current.y < box.top + edge ? current.y - box.top - edge : current.y > box.bottom - edge ? current.y - box.bottom + edge : 0;
      if (distance) scroll.scrollTop += Math.max(-14, Math.min(14, distance / 3));
    }
    const delta = (scroll?.scrollTop || 0) - current.scrollTop;
    const center = current.items[current.from].top + current.items[current.from].height / 2 + current.y - current.startY;
    let target = current.from;
    for (let index = 0; index < current.items.length; index++) {
      const item = current.items[index], middle = item.top + item.height / 2 - delta;
      if (index < current.from && center < middle) {target = index;break;}
      if (index > current.from && center > middle) target = index;
    }
    current.to = target;
    const original = current.items[current.from], last = current.items[current.items.length-1];
    const offset = Math.max(current.items[0].top-original.top, Math.min(last.top+last.height-original.top-original.height, current.y-current.startY+delta));
    setPreview({id:current.id,from:current.from,to:target,offset,space:original.height+current.gap});
    frame.current = requestAnimationFrame(draw);
  };
  useEffect(() => {
    const cancel = () => finish.current(false);
    const key = (event: globalThis.KeyboardEvent) => {if (event.key === "Escape" && gesture.current) {event.preventDefault();event.stopPropagation();cancel();}};
    const visibility = () => {if (document.hidden) cancel();};
    window.addEventListener("blur", cancel);window.addEventListener("resize", cancel);document.addEventListener("keydown",key,true);document.addEventListener("visibilitychange",visibility);
    return () => {finish.current(false,false);window.removeEventListener("blur",cancel);window.removeEventListener("resize",cancel);document.removeEventListener("keydown",key,true);document.removeEventListener("visibilitychange",visibility);};
  }, []);
  useEffect(() => {if (disabled) finish.current(false);}, [disabled]);
  const bind = (id: string) => ({
    onPointerDown: (event: PointerEvent<HTMLElement>) => {
      if (disabled || gesture.current || event.button !== 0 || !event.isPrimary || (event.target as Element).closest(interactive)) return;
      event.preventDefault();start(event.currentTarget,id,event.pointerId,event.clientY);
    },
    onPointerMove: (event: PointerEvent<HTMLElement>) => {
      const current = gesture.current;
      if (!current || current.pointer !== event.pointerId) return;
      current.y = event.clientY;
      if (!current.started && Math.abs(current.y-current.startY) >= 6) {current.started = true;frame.current = requestAnimationFrame(draw);}
      if (current.started) event.preventDefault();
    },
    onPointerUp: (event: PointerEvent<HTMLElement>) => {if (gesture.current?.pointer === event.pointerId) {gesture.current.y = event.clientY;if (gesture.current.started) {cancelAnimationFrame(frame.current);draw();}finish.current(true);}},
    onPointerCancel: () => finish.current(false),
    onLostPointerCapture: () => finish.current(false),
    onDragStart: (event: {preventDefault: () => void}) => event.preventDefault(),
    onKeyDown: (event: KeyboardEvent<HTMLElement>) => {
      if (disabled || event.target !== event.currentTarget) return;
      const current = gesture.current;
      if (event.key === " " || event.key === "Enter") {event.preventDefault();if (event.repeat) return;if (current?.id === id) finish.current(true);else if (!current) start(event.currentTarget,id,null,0);return;}
      if (current?.id !== id || current.pointer != null || !["ArrowUp","ArrowDown","Home","End"].includes(event.key)) return;
      event.preventDefault();
      current.to = event.key === "Home" ? 0 : event.key === "End" ? current.items.length-1 : Math.max(0,Math.min(current.items.length-1,current.to+(event.key === "ArrowUp" ? -1 : 1)));
      const offset = current.items[current.to].top-current.items[current.from].top + (current.to > current.from ? current.items[current.to].height-current.items[current.from].height : 0);
      setPreview({id,from:current.from,to:current.to,offset,space:current.items[current.from].height+current.gap});
      setAnnouncement(`Position ${current.to+1} of ${current.items.length}. Press Enter to save.`);
      cancelAnimationFrame(frame.current);
      frame.current = requestAnimationFrame(() => {if (gesture.current === current) current.node.scrollIntoView({block:"nearest",inline:"nearest"});});
    },
  });
  const style = (index: number): CSSProperties | undefined => {
    if (!preview) return {transform:"none",transitionProperty:"background-color, opacity, box-shadow"};
    const offset = index === preview.from ? preview.offset : preview.from < preview.to && index > preview.from && index <= preview.to ? -preview.space : preview.from > preview.to && index >= preview.to && index < preview.from ? preview.space : 0;
    return {transform:`translateY(${offset}px)`};
  };
  return {bind,style,dragging:preview?.id,announcement};
}
