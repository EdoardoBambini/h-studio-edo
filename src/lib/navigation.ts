import type { StartPage } from "./types";
import { settingsSection } from "./settingsNavigation";

export type AppPage = Exclude<StartPage, "discover"> | "help" | "settings";
/** API access is a Home subpage while retaining its stable internal route. */
export function mainPage(page: AppPage): AppPage {
  return page === "connections" ? "overview" : page;
}
export interface AppLocation {
  page: AppPage;
  section?: string;
  itemId?: string;
  chatId?: string | null;
}
/** Item details in these workspaces are dialogs, not destinations. */
export function pageLocation(location: AppLocation): AppLocation {
  if (location.page === "overview") return {page: "overview"};
  if (location.page === "settings") return {page:"settings",section:settingsSection(location.section).id};
  if (location.page === "library") return {page: "library"};
  if (location.page === "connections") return {page: "connections"};
  if (location.page === "integrations") return {page: "integrations", section: location.section === "skills" ? "skills" : "plugins"};
  return location;
}
export function locationKey(location: AppLocation) {
  location = pageLocation(location);
  return JSON.stringify([
    location.page,
    location.section || "",
    location.itemId || "",
    location.chatId ?? null,
  ]);
}
export function sameLocation(a: AppLocation, b: AppLocation) {
  return locationKey(a) === locationKey(b);
}
export function visitLocation(
  history: AppLocation[],
  index: number,
  next: AppLocation,
) {
  next = pageLocation(next);
  if (history[index] && sameLocation(history[index], next))
    return { history, index };
  const retained = history.slice(0, index + 1);
  return { history: [...retained, next], index: retained.length };
}
export function forgetChatLocation(
  history: AppLocation[],
  index: number,
  id: string,
) {
  const retained: AppLocation[] = [];
  let nextIndex = 0;
  history.forEach((location, i) => {
    if (location.page === "agent" && location.chatId === id) {
      if (i === index) retained.push({ page: "agent", chatId: null });
    } else retained.push(location);
    if (i === index) nextIndex = Math.max(0, retained.length - 1);
  });
  return {
    history: retained.length ? retained : [{ page: "overview" } as AppLocation],
    index: nextIndex,
  };
}

const scrollPositions = new Map<string, number[]>();
export function hasRememberedLocationScroll(location: AppLocation): boolean {
  return scrollPositions.has(locationKey(location));
}
export function rememberLocationScroll(
  location: AppLocation,
  root: HTMLElement | null,
) {
  if (!root) return;
  scrollPositions.set(locationKey(location), [
    root.scrollTop,
    ...Array.from(
      root.querySelectorAll<HTMLElement>(
        "[data-workspace-scroll], .manual-scroll",
      ),
    ).map((node) => node.scrollTop),
  ]);
  if (scrollPositions.size > 150)
    scrollPositions.delete(scrollPositions.keys().next().value!);
}
export function restoreLocationScroll(
  location: AppLocation,
  root: HTMLElement | null,
) {
  if (!root) return false;
  const positions = scrollPositions.get(locationKey(location)) || [];
  if (!positions.length && location.page === "help" && location.section)
    return true;
  let ready = true;
  [
    root,
    ...root.querySelectorAll<HTMLElement>(
      "[data-workspace-scroll], .manual-scroll",
    ),
  ].forEach((node, index) => {
    const position = positions[index] || 0;
    if (position > node.scrollHeight - node.clientHeight + 1) {
      ready = false;
      return;
    }
    node.scrollTop = position;
  });
  if (
    positions.length > 1 &&
    !root.querySelector("[data-workspace-scroll],.manual-scroll")
  )
    ready = false;
  return ready;
}
