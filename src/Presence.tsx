import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import "./presence.css";

const EXIT_MS = 240;

/** Keep disappearing content mounted until its fade and height transition finish. */
export function Presence({ show, children, gap = 0, onExited }: {
  show: boolean;
  children: ReactNode;
  gap?: number;
  onExited?: () => void;
}) {
  const [mounted, setMounted] = useState(show);
  const [visible, setVisible] = useState(false);
  const [height, setHeight] = useState(0);
  const content = useRef<HTMLDivElement>(null);
  const retained = useRef(children);
  const exited = useRef(onExited);
  exited.current = onExited;
  if (show) retained.current = children;

  useLayoutEffect(() => { if (show) setMounted(true); }, [show]);
  useLayoutEffect(() => {
    const element = content.current;
    if (!mounted || !element) return;
    const measure = () => setHeight(element.getBoundingClientRect().height);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [mounted]);
  useEffect(() => {
    if (!mounted) return;
    let secondFrame = 0;
    let firstFrame = 0;
    let timeout: ReturnType<typeof setTimeout> | undefined;
    if (show) {
      firstFrame = requestAnimationFrame(() => {
        secondFrame = requestAnimationFrame(() => setVisible(true));
      });
    } else {
      setVisible(false);
      timeout = setTimeout(() => { setMounted(false); exited.current?.(); }, EXIT_MS);
    }
    return () => {
      cancelAnimationFrame(firstFrame);
      cancelAnimationFrame(secondFrame);
      clearTimeout(timeout);
    };
  }, [show, mounted]);

  if (!mounted) return null;
  return <div className="motion-presence" data-visible={visible ? "true" : "false"}
    style={{height: visible ? height + gap : 0}} aria-hidden={!show || undefined} inert={!show}>
    <div ref={content} className="motion-presence-content">{retained.current}</div>
  </div>;
}

/** Retain removed keyed rows for their exit; updates with the same key never replay entry. */
export function PresenceList<T extends { id: string | number }>({items, children, gap = 0}: {
  items: T[]; children: (item: T) => ReactNode; gap?: number;
}) {
  const [rows, setRows] = useState(() => items.map(item => ({item, show: true})));
  useLayoutEffect(() => {
    setRows(current => [
      ...current.map(row => {
        const item = items.find(item => item.id === row.item.id);
        return {item: item || row.item, show: !!item};
      }),
      ...items.filter(item => !current.some(row => row.item.id === item.id)).map(item => ({item, show: true})),
    ]);
  }, [items]);
  return rows.map(row => <Presence key={row.item.id} show={row.show} gap={gap}
    onExited={() => setRows(current => current.filter(item => item.item.id !== row.item.id || item.show))}>
    {children(row.item)}
  </Presence>);
}
