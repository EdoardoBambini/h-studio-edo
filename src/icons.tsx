import type { CSSProperties } from "react";
import { materialGlyphs, materialIconNames, materialSelectedIconNames } from "./materialSymbols";

export type IconName =
  | "attachment"
  | "blocks"
  | "disabled"
  | "image"
  | "text"
  | "vision"
  | "textGeneration"
  | "imageGeneration"
  | "imageEditing"
  | "model"
  | "apiProfile"
  | "store"
  | "network"
  | "chatSharing"
  | "monitor"
  | "compose"
  | "hand"
  | "tools"
  | "robot"
  | "eye"
  | "home"
  | "panelLeftOpen"
  | "panelLeftClose"
  | "maximize"
  | "restore"
  | "layers"
  | "grid"
  | "folder"
  | "folderOpen"
  | "compass"
  | "message"
  | "plug"
  | "settings"
  | "chevron"
  | "chevronDown"
  | "arrow"
  | "arrowDown"
  | "arrowUp"
  | "arrowLeft"
  | "arrowRight"
  | "refresh"
  | "play"
  | "stop"
  | "plus"
  | "close"
  | "check"
  | "search"
  | "download"
  | "cpu"
  | "memory"
  | "gpu"
  | "activity"
  | "bolt"
  | "shield"
  | "copy"
  | "terminal"
  | "globe"
  | "external"
  | "file"
  | "harddrive"
  | "clock"
  | "info"
  | "help"
  | "alert"
  | "minus"
  | "sun"
  | "dots"
  | "upload"
  | "trash"
  | "edit";
// The semantic API stays independent of the upstream library's glyph names.
const icons: Record<IconName, keyof typeof materialGlyphs> = materialIconNames;
const selectedIcons: Partial<Record<IconName, keyof typeof materialGlyphs>> = materialSelectedIconNames;

export function Icon({name, className, style, selected = false}: {
  name: IconName;
  className?: string;
  style?: CSSProperties;
  selected?: boolean;
}) {
  const selectedIcon = selected ? selectedIcons[name] : undefined;
  const glyph = materialGlyphs[selectedIcon || icons[name]];
  return <svg data-icon={name} data-icon-variant={selectedIcon ? "filled" : undefined} className={className} style={style}
    xmlns="http://www.w3.org/2000/svg" viewBox={glyph.viewBox}
    width={18} height={18} fill="currentColor" stroke="none"
    aria-hidden="true" focusable="false">
    {glyph.paths.map((path, index) => <path key={index} {...path} />)}
  </svg>;
}
