# Workspaces, projects and settings — 14 November 2026

## Interface and navigation

- Models, Plugins and Skills use the same content-sized filter tabs and shared
  section heading typography/spacing. Model tabs no longer stretch across the page.
- Sidebar contents retain their own fixed width while the outer surface clips
  and slides. Remote mobile chat keeps its full-width sliding sidebar.
- Selecting the current page's navigation button toggles its sidebar. Back and
  Forward still follow page/subsection/chat destinations, excluding dialogs.
- Home now contains the runtime-log card. The Activity page is removed, related
  error messages point to Home, and API access precedes Extensions in the rail.
- Model and approval selectors use the same open-state outline/background.

## Projects and conversations

Projects have a persistent ID, display name, folder list and optional shared
context. The desktop editor supports multiple canonical folders. Existing
folder-based conversations receive project associations without losing data.

Projects and Recents are collapsible, initially expanded groups. Recents lists
all chats, including those also shown under a project. Both entries open the
same conversation. Overflowing titles receive a hover tooltip without stealing
mobile taps. Dots remain visible in remote chat.

The same action definitions back floating dot menus and native OS right-click
menus. Chat actions include a project submenu; drag-and-drop also assigns chats.
Deleting a project clears its associations and permissions, preserving chats and
files. Remote clients may assign chats to existing projects; project creation,
editing and deletion remain host-desktop operations, enforced by the backend.

Shared context provides bounded recent excerpts and a paginated
`search_project_chats` tool. Both require the project's sharing option and the
Read files group. References/searches exclude other projects, private configs,
reasoning and tool arguments. They are counted in request budgets. Turning
sharing off stops new cross-chat retrieval; the chat's own transcript remains.

Writes and confined terminal commands recognize each selected folder. The first
folder remains the relative-path base. If it becomes unavailable, the operation
fails rather than switching to another folder. Project scope changes discard
hidden checkpoints and rebuild model-facing context from the retained chat.

## Settings and application menus

Settings now has a searchable index with General, hChat and Provider groups.
One unsaved draft spans all subsections; save/discard confirmation appears when
leaving Settings, not when switching its sections. Invalid fields route to their
own section before showing their field error.

System instructions, tool groups and web search settings apply globally from
the next turn. Model selection, reasoning, image size and approval mode remain
per chat. The composer no longer contains Tools or a project-folder control.
Token overhead previews remain available in Settings without loading a model.

macOS has explicit hStudio, File, Edit, View, Window and Help menus. Settings and
User manual are available in the app menu. About shows the icon, name, version
and requested dedication. New chat matches the interface action, including
clearing drafts/attachments; cancelling the unsaved-settings dialog cancels the
pending creation too. Quit retains the coordinated provider/download lifecycle.

## Verification

| Layer | Result |
| --- | --- |
| Frontend | TypeScript, 456 tests and desktop/remote-chat builds pass |
| Backend on macOS | 747 Rust tests pass; 35 existing tests excluded |
| Native macOS menu | Real Cocoa menu installation and menu/action titles inspected in an isolated Tauri application |
| Windows/Linux sandbox | Actual modules typechecked with their respective Rust targets |
| Projects UI | Chromium/WebKit, both themes, desktop/mobile; create/edit/delete, multiple folders, sharing, dragging, menus, title tooltips and mobile taps |
| Settings/navigation | Both engines/themes at 1440, 900 and 640px; search, section navigation, saved drafts, leave guard, save/discard, history and native-menu event handling |
| Catalogs | Content-sized tabs, equal heading metrics/gaps, sidebar width during animation and native/floating menu action parity |
| Focus and menus | Submenu keyboard traversal, Escape and focus restoration; all-disabled remote project menus; mobile submenu taps |
| Permissions | Actual macOS multi-folder sandbox confinement; paired HTTP project access/assignment plus rejection of remote project CRUD |
| Persistence/context | Restart, transactional rollback, active-turn protection, project isolation/search, scope-change checkpoint reset and offline-primary-folder behavior |

The review caught and corrected stale project checkpoints, implicit working
directory fallback, WebKit post-drag action hover, tooltip interception of mobile
taps, menu initial-focus/return-focus timing and cancelled native New chat intents.

Native Windows/Linux application execution was unavailable. Browser checks and cross-target typechecks do not
replace those native runtime tests. The existing bundle-size warning remains a
warning; both frontend builds complete successfully.

Restart the native source app to load the new Rust commands and macOS menus;
frontend hot reload alone cannot update the running backend executable.
