import { ActionMenu } from "./ActionMenu";
import type { ActionMenuItem } from "./lib/actionMenu";

/** The same actions are used by the floating dots menu and the native menu. */
export function ChatSessionMenu({ x, y, items, onClose, trigger }: {
  x: number; y: number; items: ActionMenuItem[]; onClose: () => void; trigger?: HTMLElement;
}) {
  return <ActionMenu x={x} y={y} items={items} onClose={onClose} label="Chat actions" trigger={trigger} />;
}
