import type { CSSProperties } from "react";
export type IconName =
  | "eye"
  | "home"
  | "panelLeft"
  | "maximize"
  | "restore"
  | "layers"
  | "grid"
  | "folder"
  | "compass"
  | "message"
  | "plug"
  | "settings"
  | "chevron"
  | "chevronDown"
  | "arrow"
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
const paths: Record<IconName, React.ReactNode> = {
  help: <><circle cx="12" cy="12" r="9" /><path d="M9.5 9a2.5 2.5 0 1 1 4.1 1.9c-1 .7-1.6 1.1-1.6 2.6" /><path d="M12 17h.01" /></>,
  eye: <><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z" /><circle cx="12" cy="12" r="3" /></>,
  home: <><path d="m3 10 9-7 9 7v10H3V10Z" /><path d="M9 20v-7h6v7" /></>,
  panelLeft: <><rect x="3" y="4" width="18" height="16" rx="2" /><path d="M9 4v16" /></>,
  maximize: <rect x="5" y="5" width="14" height="14" rx="1.5" />,
  restore: <><path d="M8 8V4h12v12h-4" /><rect x="4" y="8" width="12" height="12" rx="1" /></>,
  edit: <><path d="m16 3 5 5L8 21H3v-5L16 3Z" /><path d="m14 5 5 5" /></>,
  trash: (
    <>
      <path d="M3 6h18M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2M5 6l1 14a1 1 0 0 0 1 1h10a1 1 0 0 0 1-1l1-14M10 10v7M14 10v7" />
    </>
  ),
  layers: (
    <>
      <path d="m12 3 9 5-9 5-9-5 9-5Z" />
      <path d="m3 12 9 5 9-5M3 16l9 5 9-5" />
    </>
  ),
  grid: (
    <>
      <rect x="3" y="3" width="7" height="7" rx="1.5" />
      <rect x="14" y="3" width="7" height="7" rx="1.5" />
      <rect x="3" y="14" width="7" height="7" rx="1.5" />
      <rect x="14" y="14" width="7" height="7" rx="1.5" />
    </>
  ),
  folder: <path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v10H3V7Z" />,
  compass: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="m16 8-2.5 5.5L8 16l2.5-5.5L16 8Z" />
    </>
  ),
  message: (
    <path d="M21 11.5a8.5 8.5 0 0 1-12.6 7.4L3 21l1.9-5.4A8.5 8.5 0 1 1 21 11.5Z" />
  ),
  plug: (
    <>
      <path d="m8 3 1 4m7-4-1 4M6 7h12v5a6 6 0 0 1-6 6v3m-6-11h12" />
    </>
  ),
  settings: (
    <>
      <path d="M10.124 4.997 L10.394 2.891 L13.606 2.891 L13.876 4.997 A7.25 7.25 0 0 1 15.625 5.721 L17.306 4.423 L19.577 6.694 L18.279 8.375 A7.25 7.25 0 0 1 19.003 10.124 L21.109 10.394 L21.109 13.606 L19.003 13.876 A7.25 7.25 0 0 1 18.279 15.625 L19.577 17.306 L17.306 19.577 L15.625 18.279 A7.25 7.25 0 0 1 13.876 19.003 L13.606 21.109 L10.394 21.109 L10.124 19.003 A7.25 7.25 0 0 1 8.375 18.279 L6.694 19.577 L4.423 17.306 L5.721 15.625 A7.25 7.25 0 0 1 4.997 13.876 L2.891 13.606 L2.891 10.394 L4.997 10.124 A7.25 7.25 0 0 1 5.721 8.375 L4.423 6.694 L6.694 4.423 L8.375 5.721 A7.25 7.25 0 0 1 10.124 4.997 Z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  chevron: <path d="m9 5 7 7-7 7" />,
  chevronDown: <path d="m6 9 6 6 6-6" />,
  arrow: (
    <>
      <path d="m7 17 10-10M7 7h10v10" />
    </>
  ),
  arrowUp: (
    <>
      <path d="M12 20V4m-6 6 6-6 6 6" />
    </>
  ),
  arrowRight: (
    <>
      <path d="M4 12h16m-6-6 6 6-6 6" />
    </>
  ),
  arrowLeft: <path d="M20 12H4m6-6-6 6 6 6" />,
  refresh: (
    <>
      <path d="M20 8a8 8 0 0 0-14-2L3 9m0-6v6h6m-5 7a8 8 0 0 0 14 2l3-3m0 6v-6h-6" />
    </>
  ),
  play: <path d="m8 4 12 8-12 8V4Z" />,
  stop: <rect x="5" y="5" width="14" height="14" rx="1" />,
  plus: <path d="M12 5v14M5 12h14" />,
  close: <path d="m6 6 12 12M6 18 18 6" />,
  check: <path d="m5 12 4 4L19 6" />,
  search: (
    <>
      <circle cx="10.5" cy="10.5" r="6.5" />
      <path d="m16 16 5 5" />
    </>
  ),
  download: (
    <>
      <path d="M12 3v12m-5-5 5 5 5-5M4 16v5h16v-5" />
    </>
  ),
  cpu: (
    <>
      <rect x="6" y="6" width="12" height="12" rx="2" />
      <rect x="9" y="9" width="6" height="6" rx="1" />
      <path d="M9 2v4m6-4v4M9 18v4m6-4v4M2 9h4m-4 6h4m12-6h4m-4 6h4" />
    </>
  ),
  memory: (
    <>
      <rect x="3" y="6" width="18" height="12" rx="1.5" />
      <path d="M7 10v4m5-4v4m5-4v4M6 18v3m4-3v3m4-3v3m4-3v3" />
    </>
  ),
  gpu: (
    <>
      <rect x="3" y="6" width="18" height="12" rx="1.5" />
      <circle cx="13" cy="12" r="4" />
      <path d="M3 10h4m-4 4h4m0 4v3m4-3v3m4-3v3m-2-13v8m-4-4h8" />
    </>
  ),
  activity: <path d="M2 12h5l3-8 4 16 3-8h5" />,
  bolt: <path d="m13 2-9 12h7l-1 8 10-12h-7l1-8Z" />,
  shield: (
    <>
      <path d="m12 3 8 3v6c0 5-8 9-8 9s-8-4-8-9V6l8-3Z" />
      <path d="m8 12 3 3 5-6" />
    </>
  ),
  copy: (
    <>
      <rect x="8" y="8" width="12" height="13" rx="2" />
      <path d="M16 8V3H3v13h5" />
    </>
  ),
  terminal: (
    <>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="m7 9 3 3-3 3m6 0h4" />
    </>
  ),
  globe: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M3 12h18M12 3a18 18 0 0 1 0 18 18 18 0 0 1 0-18Z" />
    </>
  ),
  external: (
    <>
      <path d="M14 3h7v7m0-7L10 14m0-10H3v17h17v-7" />
    </>
  ),
  file: (
    <>
      <path d="M14 3H5v18h14V8l-5-5Z" />
      <path d="M14 3v5h5M8 13h8m-8 4h5" />
    </>
  ),
  harddrive: (
    <>
      <path d="m5 4-3 12v4h20v-4L19 4H5Z" />
      <path d="M2 15h20m-6 3h1m2 0h1" />
    </>
  ),
  clock: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 7v5l3 2" />
    </>
  ),
  info: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 11v6m0-10v1" />
    </>
  ),
  alert: (
    <>
      <path d="m12 3 10 18H2L12 3Z" />
      <path d="M12 9v5m0 3v1" />
    </>
  ),
  minus: <path d="M5 12h14" />,
  sun: (
    <>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5" />
    </>
  ),
  dots: (
    <>
      <circle cx="5" cy="12" r="1" />
      <circle cx="12" cy="12" r="1" />
      <circle cx="19" cy="12" r="1" />
    </>
  ),
  upload: (
    <>
      <path d="M12 16V3m-5 5 5-5 5 5M4 16v5h16v-5" />
    </>
  ),
};
export function Icon({
  name,
  className,
  style,
}: {
  name: IconName;
  className?: string;
  style?: CSSProperties;
}) {
  return (
    <svg
      data-icon={name}
      className={className}
      style={style}
      width="18"
      height="18"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.65"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {paths[name]}
    </svg>
  );
}
