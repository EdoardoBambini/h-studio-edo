# Sidebar navigation and attachments — 14 November 2026

## Sidebar behavior

All six page sidebars use the same fixed width, title baseline, row height,
selection outline and nested-action spacing. Indexed sidebars share an optional
search field, hidden initially, with an accented search toggle:

- hChat: `Search chats...`
- User manual: `Search topics...`
- Settings: `Search settings...`

Escape closes and clears the search. Chat searches reveal matching groups even
if they were collapsed, without changing their saved expanded state. Projects
and Recents show their chevrons on hover or keyboard focus. Individual projects
use an open/closed folder icon, with no additional chevron. Their action button
is inset inside the row. Child rows extend to both parent edges while their
labels retain the hierarchy indent. Nested actions have a distinct hover on
selected and unselected rows.

Explicit manual index clicks now jump to the chosen heading, including repeated
clicks on the current destination. They no longer restore an older reading
position. Back and Forward still restore that reading position. Settings uses
the same distinction; its parent groups remain expanded.

Desktop chat-to-project moves use pointer capture, separate from incoming OS
file drops. This also avoids the native file-drag interception present in the
macOS window configuration: its platform-specific windows array replaces the
base array and uses Tauri's enabled drag/drop default. Escape cancels a move,
edge dragging scrolls the sidebar, and dropping does not accidentally open the
source chat. Remote chat keeps its existing browser drag path.

## Menus and tools

Floating and native context menus use the same action definitions, disabled
states and action groups. Destructive operations are separated from editing and
organization; removing an existing project assignment is also separated inside
the project submenu. Native menu icons use the same locally bundled vector
family, rendered into RGBA images. Submenus are constructed explicitly to
preserve their hierarchy when they have icons. Request-specific IDs avoid
Tauri callback collisions between overlapping menu builds. Temporary native
image/submenu handles are released after construction.

The Tools settings children now reach their parent's right edge; aggregate and
individual switches align. Cost labels and the explanatory/breakdown footer use
consistent spacing. The Chat sharing action was removed from the composer.

## Attachments

Draft, user and assistant files share one compact horizontal card with a square
thumbnail or paperclip fallback, filename, type, size and a square action. Draft
cards have Remove; saved cards have Download. Touch actions have 44px targets.

- Draft cards remain above the input.
- User files appear above and outside the message bubble.
- Assistant files appear after the response, before the timestamp/copy controls.

Actual Markdown artifact links/images, including reference syntax, are moved
into this area and deduplicated. Literal code examples remain literal. Cards
open a centered preview with a dark backdrop, close control and, for saved
files, a download action. Images, bounded text and local paged PDF previews are
supported. Other types have an explicit file-type fallback. Unsupported or
corrupt images fall back without leaving a broken thumbnail.

PDF previews use a lazy official PDF.js compatibility build and local worker,
not an iframe or third-party document service. Only the current page is drawn;
canvas/image allocations are bounded. Document actions, forms, scripts and XFA
are not activated. HTML and SVG uploads are shown as text, never active pages.
The remote asset server now serves `.mjs` workers with the correct JavaScript
MIME type. Its existing path and asset-type checks remain enforced. The PDF.js
license is included with packaged third-party licenses.

Right-click offers Remove/Download and the OS file-manager action. Finder/File
Explorer access is desktop-only; browser clients see the corresponding disabled
option. Draft original paths live only in the desktop process/UI, and are never
sent with the message. Saved files reveal their existing private artifact,
without making extra copies that could survive chat deletion. If the desktop
account cannot access that store, the reveal action reports it; download remains
available through the existing owner channel.

File drag highlights the conversation surface and adds files on drop. Native
file selection/drop commands are local-only and absent from remote-chat and
provider-owner command surfaces. Existing six-file/10 MiB aggregate bounds are
preserved. Native reads validate regular files and canonical paths, and reveal
requires a previously selected path. Failed batches grant no reveal access.

## Verification

- TypeScript, desktop build and shared-chat build pass.
- 464 frontend tests pass; 752 Rust tests pass, with the existing 35 explicitly
  ignored environment-dependent checks.
- Desktop/theme script checks: eight pass; production dependency audit: zero
  reported vulnerabilities.
- Chromium and WebKit, dark and light, desktop and phone viewports: actual
  Harness/ChatTranscript placements, preview open/close, PDF pages, browser
  download events, context actions, remove, malformed files, safe text and whole
  conversation drops were exercised. No invalid paragraph nesting or horizontal
  card overflow was found.
- Manual anchors, repeated destinations, history restoration, search and Tools
  parenting were exercised in the actual App. All six sidebars were compared;
  an additional 72-transition navigation run passed. Layout checks wait for page
  motion and permit subpixel rounding rather than requiring identical floats.
- Desktop pointer moves were exercised in both browser engines, including
  cancellation, target highlighting, assignment and subsequent normal clicks.
- Actual Cocoa menu objects were inspected in an isolated, windowless native
  app: item/submenu icons, child hierarchy and separator survived temporary
  handle release. No user app, provider, service or data was changed by this test.
- PDF rendering also passed inside an isolated native macOS WKWebView using
  `tauri://` assets and the production content-security policy: the local worker
  parsed a 30-page PDF and rendered its first page to a nonblank canvas. The
  temporary hidden test window used print rendering intent to avoid waiting for
  a hidden-window animation frame. Visible display rendering was separately
  exercised in both browser engines. Native custom protocols use a local blob
  worker wrapper; only the native worker policy permits that wrapper.
- Remote HTTP tests verify module-worker MIME, attachment metadata, authenticated
  downloads and rejection of the new desktop-only commands.

One earlier full Rust run timed out in the pre-existing fake-runtime startup
fixture while browser checks were active. Its isolated rerun and a subsequent
complete run passed; no runtime behavior or test timeout was changed. An earlier
sidebar QA wait lacked destination-specific diagnostics; instrumented and stress
reruns passed without an application change.

The user’s already-running native process was not replaced or driven with OS
mouse automation. Windows/Linux native windows were not available for direct
interaction. Their shared paths and OS APIs were reviewed; this is not a claim
of native execution on those systems. Restart the source app to load the new
native commands/configuration.

## Screenshots

UI screenshots use the real components with isolated sample conversations/files.

- [Desktop conversation](../../artifacts/composed-attachments/webkit-dark-desktop-conversation.png)
- [Mobile conversation](../../artifacts/composed-attachments/webkit-dark-mobile-conversation.png)
- [Image preview](../../artifacts/composed-attachments/webkit-dark-desktop-draft-preview.png)
- [PDF preview](../../artifacts/composed-attachments/webkit-dark-desktop-pdf-preview.png)
- [File drop](../../artifacts/composed-attachments/webkit-desktop-drop-overlay.png)
- [Attachment menu](../../artifacts/composed-attachments/attachment-context-menu.png)
- [hChat sidebar](../../artifacts/sidebar-current/webkit-dark.png)
- [Manual search](../../artifacts/sidebar-navigation-current/manual-webkit-dark.png)
- [Tools settings](../../artifacts/sidebar-navigation-current/tools-webkit-dark.png)
