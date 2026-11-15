# Interface redesign — 14 November 2026

## Scope

The shared interface now uses Fira Code Variable, light-weight Material Symbols Sharp icons, opaque neutral
surfaces, square geometry, explicit control edges and a compact spacing/type
scale. Desktop and remote chat share these assets and recipes. This work changes
presentation and component classes; inference, permissions, persistence, model
loading, downloads and connection protocols retain their existing behavior.

Reusable `surface-card`, `surface-inset`, `surface-popover`, `icon-control`,
`section-sidebar` and `catalog-entry` classes replace independent treatments
across panels, metrics, models, extensions, readers, dialogs and navigation.
Inputs have an inset animated focus outline. Switches, checkboxes, radio file
selectors, sliders, scrollbars use square geometry. The shared loading indicator uses thin segments. OS-owned window corners and meaningful charts retain their geometry.
Blurred overlays now darken underlying content. Orange accents identify actions and hStudio attribution. Status colours use
green success/ready, red errors and blue information/loading. Font and icon licenses are bundled in native resources.

## Checks

- All **452 frontend tests across 57 files** passed.
- TypeScript and production desktop + shared-chat frontend builds passed.
- Four contrast tests cover all normal reading surfaces in both themes, normal
  and status text at WCAG AA, plus field boundaries and focus indicators.
- Chromium and WebKit rendered the actual components against disposable native
  bridge fixtures. The full App checks visited Home, Models, Extensions, API
  access, Activity, User manual and Settings, including metadata/profile dialogs
  and theme changes. No page errors, unexpected blur or control overflow found.
- Sixteen chat combinations covered Chromium/WebKit, both themes, desktop widths
  1280/820 and touch widths 390/320. Tests exercised populated Markdown/code,
  workflow/reasoning disclosures, model/reasoning selection, approval dropdown
  and confirmation, 44px touch controls, 16px input text, and a 400px-high
  keyboard-sized viewport. No page errors or document overflow found.
- Separate catalog checks covered models/plugins/skills, both themes and widths
  1366/1024/760, including long names/paths, action menus, detail readers and
  manual navigation/collapse/scroll. The manual sidebar returns to 248px after
  expansion.
- Independent control checks covered both themes in Chromium/WebKit, square
  32px regular and 28px small icon buttons, window-control geometry, focus and
  normal/custom select behavior. These found and corrected a switch thumb
  alignment discrepancy and inconsistent field heights. Eight final combinations
  (two engines, two themes, 1200/320px) confirm every single-line field at 32px,
  working custom entry and square checkboxes with click/keyboard/disabled and
  forced-colours handling.
- Additional full-App checks at 1024×780 in both themes/engines exercised every
  profile tab (including active LoRA and custom Sampling), all three connection
  modes, named key creation/rotation confirmations and Advanced settings. No
  clipped controls, layout overflow or page errors were found.

These are source frontend/component checks on macOS. Platform user agents in
fixtures and the WebKit engine do not constitute native Windows or Linux
execution. No OS service setup, real model generation or release installation
was needed or claimed for this appearance change. The existing Vite warning
about large chunks remains; builds complete successfully.

## Reference

See [UI-DESIGN-SYSTEM.md](../UI-DESIGN-SYSTEM.md),
[UI-TYPOGRAPHY.md](../UI-TYPOGRAPHY.md) and [UI-ASSETS.md](../UI-ASSETS.md).

## Final icon family, typography and interaction

The complete semantic icon registry now uses the official Material Symbols
Sharp static SVGs at weight 300, pinned to a specific upstream revision. The
paths are embedded locally and retain the original semantic keys and all
SVG-dependent menu/transport controls. Lucide and its unused license were
removed. Typeface reduction and separate semantic weights preserve the 16px
mobile text-entry rule. General text and controls use 12px, chat 13px, supporting
text 11.5px, and the smallest details 11px. Descriptions use weight 350, prose
400, labels 500 and headings 550; see the typography guide for the full scale.

Extensions no longer overrides the shared sidebar background or list geometry.
All section sidebars use contiguous 34px rows, matching headers and group labels.
Secondary model/plugin/skill card actions reveal on hover or keyboard focus,
remain visible while their menu is open, and stay available on touch screens.
Their space remains reserved, avoiding row shifts. Status markers stay visible.
Hover background, colour, border and shadow changes are immediate; movement,
sidebar opening, disclosures, focus outlines and presence animations remain.

The final revision passed all 452 frontend tests, four contrast checks,
TypeScript and both production frontend builds. Chromium/WebKit checks repeated
the 16 chat combinations and catalog layouts at three widths in both themes.
Additional interaction checks covered hover-hidden actions, keyboard focus,
touch visibility, open-menu persistence and stable card geometry. Actual App
fixtures confirmed the matching sidebar metrics, zero list gaps and retained
180ms sidebar motion across Models, Extensions, API access, manual and hChat.

## Nested alignment and state feedback

Nested workflow disclosures, project-chat rows and provider model rows now reach
their parent's right edge instead of accumulating end padding. Project-chat
titles align with the project title after its folder icon. The main page rail
retains its separate 8px gaps; contiguous section lists stay gap-free.

Modal headers use a shared centred title/action row with supporting details
below. Switch thumbs slide in both directions over 200ms and respect reduced
motion. Inner catalog actions have a distinct immediate hover against the
highlighted card. State colours now use vivid accessible blue, green and red,
with a restrained glow on state lights and the online provider indicator.

Checks covered 12 nested-geometry combinations and 56 modal-header combinations
in Chromium/WebKit, two themes and narrow/wide views. All measured nested right
edges and project title starts aligned within 1px; wrapped titles and additional
actions stayed centred without overflow. Switch checks observed intermediate
positions in both directions and verified reduced motion. Additional checks
verified distinct nested-button hover, separate state colours, active light
halos and no halo on stopped indicators in both themes/engines. The 452 frontend
tests, contrast checks, TypeScript and both frontend builds passed again.

## Selected navigation icons and provider actions

The main navigation explicitly requests official filled/inverted Sharp glyphs
for its active item. The Models cube has three filled faces separated by negative
space; Activity retains precisely the same path in either state. Icons elsewhere
remain unfilled. All eight page selections were exercised in both themes and
both engines, checking that only the active rail icon changes and that changing
pages restores the previous icon. The generator verified all ordinary and
selected SVG paths against the same pinned upstream source.

The provider panel also had a measurable layout defect during state changes:
its conditional disabled-control hint could shrink below the button's intrinsic
width, leaving the button beyond its container. A stable, nonshrinking action
column now wraps both provider and per-model controls, with the identity column
taking the remaining space. The intermittent doubled-bezel raster appearance in
the supplied screenshot was not reproduced exactly in the headless engines;
the confirmed overflow itself was reproduced and corrected.

## Motion and access-mode follow-up

The chat's scroll-to-bottom button inherited a press transform that overrode
its horizontal centring. Centring now uses an independent translate; the press
and presence transforms affect only vertical motion and scale. Sixteen
Chromium/WebKit, theme and viewport combinations confirmed a stable horizontal
centre within 0.3px while pressing, releasing and hiding, plus complete native
smooth scrolling, touch and reduced-motion behavior. An audit found no other
centred button using the same conflicting transforms.

Tools-dialog opening also reproduced a stale scroll-fade offset in both engines:
when the modal's transform animation ended, its fixed-overlay containing block
changed, leaving the old counter-transform in place until another update. The
overlay manager now tracks geometry-changing animations and transitions on
relevant scroll surfaces, remeasuring during motion and synchronously at its end
or cancellation. The fix applies to dialogs, menus and sidebars rather than
delaying or hiding fades during opening.

Full access uses the red semantic palette for its trigger, icon, option
description and confirmation action. General warnings and primary actions retain
their existing orange accent.

Independent per-frame checks reproduced a 31px fade jump before the change.
Afterwards, Tools and API-profile dialogs stayed aligned within 0.042px;
overflowing selectors and the moving remote sidebar measured 0px error across
both engines. No page errors, React flush warnings or resize-observer loops
occurred. Eight Full-access colour/confirmation combinations passed in desktop
and touch views. All 452 frontend tests, contrast checks, TypeScript, both builds
and the full App navigation/dialog checks passed after these fixes.

## Full-range virtual chat history

The former optimization used browser `content-visibility` with a fixed 160px
placeholder for old turns. All messages were already present, but the scroll
range grew as the browser replaced those placeholders with measured layout.
The new renderer uses pinned TanStack Virtual packages to represent the entire
history range while mounting only nearby turns. Estimates account for text,
wrapping and default collapsed work; measured heights replace estimates. Small
chats render normally without the old placeholder rule. An LRU retains compact
layout/disclosure metadata for eight chats without copying raw messages.

Stable keys preserve expanded/previously-opened lazy details as turns unmount.
Explicit end/offset commands wait for the first real viewport measurements,
and shared scroll controls preserve history restoration and streaming behavior.
The inference history, token accounting and compaction code are unchanged.
Both TanStack packages' MIT notice is bundled with native resources.

The stress fixture contains 320 turns/1,600 messages with Markdown, code and
tools. Before the change it mounted about 40,000 DOM nodes and all 320 turns;
the virtual window mounts about 750 nodes and five turns at the latest message,
with roughly 20 mounted Markdown blocks instead of 1,280. These measure bounded
rendering work rather than total process RAM or a normalized load-time benchmark.
A separate 1,000-turn/5,000-message
fixture retains a similarly bounded rendered window and supports a direct jump
to its first message.

The independent browser checks passed 36 scenarios across Chromium/WebKit,
both themes and desktop/mobile widths: direct jumps/streaming, persisted
disclosures, copy/link/artifacts, approval/error flow, chat restoration, one-drag
scrollbar jumps, width and keyboard resizing, the small-to-virtual threshold,
and the 1,000-turn stress case. Initialization and restoration commands wait for
real geometry; reading anchors are captured before width estimates change.

## Tool grouping and rail sizes

Tools now groups its six capabilities in a collapsed-by-default inset card.
The All tools control applies one configuration change and supports all, none
and mixed states; a centred thumb/dash indicates partial selection. Its
aggregate checkbox semantics are separate from ordinary switches. Sixteen
browser/theme/desktop/mobile/working-state checks verify configuration,
independent expansion, estimates, management links and disabled states.

The jump-to-latest button shows the shared loading indicator during an active
turn. Main-rail buttons are now 40px with 24px icons, preserving the rail's 56px
width. Twelve browser/theme/width combinations confirm those bounds.

## Shared sliding tabs

Nine horizontal tab/filter rails now use one `Tabs` implementation across
Models, Plugins, Skills, profile editing, folder/marketplace settings, chat
sharing and client instructions. Existing selection handlers, ARIA attributes,
panel IDs and controls remain with their original owners. A distinct square
container holds a measured background highlight that slides horizontally and
adapts its width in 200ms. Initial placement does not animate from an incorrect
position. Resize/font measurements, single-row overflow, rail-only scrolling,
tablist keyboard navigation and reduced motion are shared behavior.

Eight isolated browser/theme/width combinations verified intermediate positions
of the moving highlight, first placement, resizing, overflow, keyboard behavior
and reduced motion. Fifty-six selection changes on actual catalog/settings/chat
sharing components passed in Chromium/WebKit and both themes. The full App,
profile and connection checks also passed with the shared tabs in place.

## Theme interaction states and resource boundaries

Neutral hover backgrounds now use opaque theme surfaces instead of alpha
overlays that could composite to the resting button colour. Shared buttons,
selectors, menus, navigation, file choices, disclosures and chat controls use
distinct hover and selected/selected-hover states. Nested actions remain
distinct from their parent; disabled controls do not react. Full access and
provider status colours are preserved. The sliding tab highlight uses the
same selected-state palette in both themes.

Actual Chat sharing and boot-diagnostic buttons, 56 shared-button cases,
four selector flows and 76 component-state checks passed in Chromium and
WebKit across both themes. Checks included keyboard focus, busy/disabled
controls and mocked actions without changing system settings. Page navigation,
profiles, metadata and geometry passed in both engines. All 453 frontend tests,
the palette checks and both frontend builds passed.

Resource bars now show a 1px inset boundary between System and hStudio when
both portions are nonzero. It does not change their percentage widths or add
layout space. Seventy-two rendered combinations covered both engines/themes,
compact/normal bars, zero/unknown attribution and inconsistent values.
