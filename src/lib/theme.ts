import { useLayoutEffect, useState } from "react";

export type ThemePreference = "system" | "light" | "dark";
export type ResolvedTheme = "light" | "dark";

export const THEME_STORAGE_KEY = "hstudio.theme";
const SYSTEM_THEME_QUERY = "(prefers-color-scheme: dark)";

export function isThemePreference(value: unknown): value is ThemePreference {
  return value === "system" || value === "light" || value === "dark";
}

export function resolveTheme(preference: ThemePreference, systemDark: boolean): ResolvedTheme {
  return preference === "system" ? (systemDark ? "dark" : "light") : preference;
}

export function cachedThemePreference(): ThemePreference {
  try {
    const value = localStorage.getItem(THEME_STORAGE_KEY);
    return isThemePreference(value) ? value : "system";
  } catch {
    return "system";
  }
}

function systemDark() {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia(SYSTEM_THEME_QUERY).matches : false;
}

export function applyTheme(preference: ThemePreference): ResolvedTheme {
  const resolved = resolveTheme(preference, systemDark());
  if (typeof document === "undefined") return resolved;
  const previous = document.documentElement.dataset.theme;
  document.documentElement.dataset.theme = resolved;
  document.documentElement.style.colorScheme = resolved;
  try { localStorage.setItem(THEME_STORAGE_KEY, preference); } catch { /* Storage is optional. */ }
  let browserChrome = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
  if (!browserChrome) {
    browserChrome = document.createElement("meta");
    browserChrome.name = "theme-color";
    document.head.append(browserChrome);
  }
  browserChrome.content = resolved === "light" ? "#f8f8f8" : "#101010";
  if (previous !== resolved) window.dispatchEvent(new CustomEvent("hstudio-theme-changed", {detail: resolved}));
  return resolved;
}

/** Apply the last appearance before React renders; the saved settings remain authoritative. */
export function initializeTheme(): ResolvedTheme {
  return applyTheme(cachedThemePreference());
}

/** Undefined while settings load preserves the cached appearance until they arrive. */
export function useAppTheme(preference?: ThemePreference): ResolvedTheme {
  const selected = preference ?? cachedThemePreference();
  const [resolved, setResolved] = useState<ResolvedTheme>(() => resolveTheme(selected, systemDark()));
  useLayoutEffect(() => {
    const refresh = () => setResolved(applyTheme(selected));
    refresh();
    if (selected !== "system" || typeof window.matchMedia !== "function") return;
    const media = window.matchMedia(SYSTEM_THEME_QUERY);
    media.addEventListener("change", refresh);
    return () => media.removeEventListener("change", refresh);
  }, [selected]);
  return resolved;
}
