import { memo, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { materialGlyphs, materialGlyphProfiles, materialIconNames, materialSelectedIconNames } from "./materialSymbols";

import { observeIconSize, type IconProfile } from "./lib/iconSizing";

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

export const Icon = memo(function Icon({name, className, style, selected = false}: {
  name: IconName;
  className?: string;
  style?: CSSProperties;
  selected?: boolean;
}) {
  const element = useRef<SVGSVGElement>(null);
  const [profile, setProfile] = useState<IconProfile>("compact");
  useLayoutEffect(() => {
    if (element.current) return observeIconSize(element.current, setProfile);
  }, []);
  const selectedIcon = selected ? selectedIcons[name] : undefined;
  const glyph = materialGlyphProfiles[profile][selectedIcon || icons[name]];
  return <svg ref={element} data-icon={name} data-icon-profile={profile} data-icon-variant={selectedIcon ? "filled" : undefined} className={className} style={style}
    xmlns="http://www.w3.org/2000/svg" viewBox={glyph.viewBox}
    width={16} height={16} fill="currentColor" stroke="none"
    aria-hidden="true" focusable="false">
    {glyph.paths.map((path, index) => <path key={index} {...path} />)}
  </svg>;
});
