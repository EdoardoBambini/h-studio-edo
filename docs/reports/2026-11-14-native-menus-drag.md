# Native menu symbols and drag feedback — 14 November 2026

## macOS menu icons

The previous menu path rendered interface SVGs into 18×18 RGBA images and asked
AppKit to display them as 18-point icons. On Retina this enlarged a single-scale
bitmap. macOS menus now use a local AppKit menu adapter and genuine SF Symbols
retained as template NSImages. The system handles display scale, appearance,
selection and disabled tint without rasterizing the symbol in JavaScript.

The action definitions, separators, submenus and disabled rules remain shared
with floating menus. Only enabled leaf actions can execute, and results from a
superseded popup are ignored. Plain labels retain literal ampersands. Native
positioning uses the view's bounds/orientation and CSS viewport ratio, so browser
zoom is separate from Retina density. Menus have bounded size/depth, and the
new command is local to the desktop, excluded from provider/remote RPC.

Windows/Linux retain their existing native SDK menu path and icon fallback;
this change does not claim to replace their icons with Apple symbols.

## File drop geometry

The installed Wry 0.57.1 source sends AppKit and GTK drag coordinates as logical
points; Win32 sends physical client pixels. Tauri labels each as a physical
position without doing the same conversion. Dividing the macOS value by DPR
again shifted the accepted region to the right, creating the reported left gap.

The app now maps each platform's actual units through native webview dimensions,
monitor scale and DOM viewport dimensions. Monitor/resize events invalidate the
cache; entering a drag refreshes it, and completed metrics re-evaluate the current
hover. File moves do not perform native calls on every mouse event. Drops wait
for current geometry and handle out-of-order responses rather than committing
with stale dimensions. The sidebar stays outside the conversation drop target.

Review this platform conversion again if the Wry/Tauri drag coordinate contract
changes in a future dependency update.

## Floating chat drag image

Pointer-driven chat moves now show a floating row containing the real chat
title, source-row width and the sidebar's typography/surface. It tracks the
pointer directly, stays within the viewport and does not intercept hit testing.
Only this small DOM layer moves during animation frames; the conversation is
not rerendered for every pointer position.

The preview clears on drop, Escape, lost capture, blur, source removal, chat
navigation, sidebar closing, modal opening and unmount. Cancelled pointer gestures
keep their delayed mouseup from opening the source chat. Keyboard/accessibility
activations remain usable independently of that cancelled gesture.

## Verification

- 474 frontend tests and 754 Rust tests pass; 35 existing environment-dependent
  Rust checks remain explicitly ignored. TypeScript and both frontend builds pass.
- Actual isolated Cocoa audit on Retina 2×: edit/folder/remove icons are
  NSSymbolImageRep objects, templates at 18 points, with correct hierarchy,
  separators, raw labels, disabled children and nested selection callbacks.
- Actual isolated WKWebView with the app's overlay titlebar: DOM viewport
  1240×900, native viewport 2480×1800, DPR/scale 2; Wry emitted points such as
  (305,60), (700,400) and (1235,880) without scaling. This reproduces and explains
  the previous left-edge failure. Temporary native audit examples were removed
  and did not alter the user's running app, provider, services or data.
- Chromium/WebKit: twelve platform/density combinations exercised left/middle/
  right/outside hits, file additions, 125% zoom, immediate resize/drop and
  delayed/superseded metric responses. Windows/Linux platforms are simulated
  according to the inspected native implementation, not native machine runs.
- Chromium/WebKit, dark/light, DPR2: pointer tracking, noninteractive preview,
  title overflow, viewport clamp, assignment, Escape and cleanup paths pass.
  Further keyboard/cancel tests verify delayed mouseup suppression, navigation
  and the next normal mouse click.

[Drag preview screenshot](../../artifacts/chat-drag-preview/webkit-dark.png)

Native code changes require restarting the source app.
