# Interface design system

Desktop and shared browser chat use one compact, code-oriented interface. The
visual system is defined in source, rather than individual page overrides.

## Foundations

- **Type** — locally bundled Fira Code Variable for text, labels, code and logs.
  Use semantic sizes from [UI-TYPOGRAPHY.md](UI-TYPOGRAPHY.md).
- **Colour** — opaque neutral surfaces from `src/theme.css`, with light, dark
  and OS-following modes. Orange identifies primary actions, selections and
  hStudio resource attribution. Success/ready uses green, errors red, and
  information/progress blue, with readable saturated variants in both themes.
  Indeterminate loading indicators use the neutral foreground.
  Warning uses orange; Full access uses red. Syntax and third-party artwork retain
  their semantic colours.
- **Geometry** — application controls, cards, menus and dialogs have square
  corners. OS-owned window corners keep the platform's native shape. Charts,
  images and the context ring retain their meaningful geometry.
- **Rhythm** — shared `--space-1` through `--space-6` are 4, 8, 12, 16, 20
  and 24 pixels. Prefer these tokens for internal spacing and layout gaps.
- **Icons** — use the semantic `Icon` registry, backed by size-specific Material Symbols Sharp.
  Operational icons use 16px for compact actions, 20px for sidebar rows and card
  headings, and 24px for the main navigation and model/plugin artwork. Use the
  shared `--icon-size` (16px) for ordinary icon controls. Keep the control's hit
  area unchanged when changing its icon size. Micro indicators/chevrons may use
  11–14px, and empty-state/drop/preview illustrations may use larger sizes.
  Avoid arbitrary 15/17/18/22px SVG sizes. The registry selects the correct weight
  and optical geometry from the rendered size; call sites should not add strokes
  or sharp-edge overrides.
  App and third-party logos retain their identities. See [UI-ASSETS.md](UI-ASSETS.md).
  Main-navigation selection uses the family's filled/inverted variant where
  appropriate; line-only metric glyphs retain their outlines.

## Reusable surfaces

`src/ui-surfaces.css` owns the common recipes. Add a layout class for placement,
without redefining the same background, border, radius and shadow on each page.

| Recipe | Purpose | Examples |
| --- | --- | --- |
| `surface-card` | Main bordered surface | Panels, statistics, catalog entries, chat composer |
| `surface-inset` | Recessed content or detail | Folder/source rows, plugin connections, code/readers |
| `surface-popover` | Opaque floating surface with a small hard offset shadow | Dialogs, menus, tooltips |
| `icon-control` | Square, fixed-size icon action | Navigation, copy, menu, close and download actions |
| `section-sidebar` | Fixed-width section navigation | Home, chats, models, extensions, settings and manual |
| `catalog-entry` | Shared horizontal title/description/action layout | Models, plugins and skills |

Use `Panel`, `Button`, `Modal`, `Field`, `Select`, `Switch`, `Notice`, `Setting`
and `StatCard` from `src/ui.tsx` for shared behavior. A small button is 28px high,
standard controls are 32px high, sidebar rows have a 34px minimum. An icon-only
button is square. Main-navigation buttons are 40px within the unchanged 56px
rail, with 24px icons; shared glyphs use the family’s weight 300.
Mobile chat actions retain 44px targets, with smaller secondary actions where
space requires it. Text entry on touch-sized screens remains at least 16px to
avoid automatic focus zoom.

## Interaction

- Use background/border changes and a 1px press translation; avoid
  embossing and glass blur. State lights have a small coloured halo; ordinary
  text and surfaces stay crisp.
- Hover colour, background and border changes are immediate. Keep movement,
  disclosure, page/sidebar and presence animations brief rather than removing
  motion globally.
- Use opaque `--surface-hover` for neutral hover states, and
  `--surface-selected` / `--surface-selected-hover` for selection and its hover.
  Alpha overlays can blend into the same colour as a resting control on a
  different parent surface. Keep nested actions distinct with
  `--surface-nested-hover`; disabled controls retain their resting appearance.
- All section sidebars share the same background, hierarchy and row geometry.
  Clickable list rows are contiguous; spacing belongs between groups instead.
- Sidebar contents have a fixed-width inner layer. Opening and closing clip
  and slide that layer instead of shrinking its text layout. The mobile shared
  chat retains its full-width sidebar and moves that complete surface.
- Home groups Overview and API access in its section sidebar. Both destinations
  select Home in the main rail; API access has no separate rail button.
- A collapsed section sidebar has a floating hover preview beside the main rail,
  with slightly lower opacity. Clip its surface 4px at the top, left and bottom;
  do not move its contents or right edge from the full sidebar’s coordinates.
  Opening/closing uses the ordinary 180ms motion and 120ms opacity transition.
  Switching root pages within an open preview replaces content without restarting
  motion. Keep page navigation open while hovered. Dialogs and their backdrop
  render above the preview, so covering it ends its hover normally. Replace it
  with the same root’s full sidebar without replaying an opening animation.
  Use a simplified control set but retain the shared styles, spacing, group
  hierarchy and empty states. Hovering never navigates, starts setup or loads a
  model; selecting a preview entry does not force the full sidebar open.
- In hChat, the title, search and New chat action stay outside the scrolling
  projects/conversations list. Its fades, scrollbar and drag autoscroll use only
  the list's bounds. Leave 8px below the fixed action and show a full-width
  sidebar divider beside the top fade only while the list is away from its start.
- Indexed sidebars share a title-row search toggle. Keep search hidden initially,
  highlight its toggle while open and close/clear it with Escape. Use the same
  title height, row height and selected outline across all page sidebars.
- The Settings index follows the visible section while its page scrolls,
  independently of navigation history. Keep an explicitly chosen short section
  selected when its anchor jump clamps at the bottom; layout changes alone
  must not override that choice. Scrolling a text field does not move the page
  selection. Recalculate section visibility after resizing or content changes.
- A nested row spans the complete parent width; indent its text, not the row.
  Project folders show their open/closed state through the folder icon. Group
  chevrons reveal on hover or keyboard focus, and nested action buttons keep
  their own contrasting hover surface even on unselected rows.
- Catalog filters fit their contents inside a shared row; installed/discovery
  section headings use `CatalogSectionHeading` for one type and spacing recipe.
- Entity actions have one action definition. Three-dot controls open the shared
  floating menu, with keyboard/touch submenus; right-click in the native app
  opens an OS menu. Remote web chat retains the floating path. Preserve disabled
  actions and restore focus, rather than maintaining two sets of permissions.
- Separate destructive actions from ordinary editing/organization actions in
  both menus. macOS context menus use the system's vector/template symbols;
  floating menus use the interface icon family. Preserve submenu icons and
  disabled-action rules on both paths.
- Internal desktop chat moves use pointer capture, separately from native
  incoming-file drag events. File drops highlight the conversation surface,
  never the whole window or another page.
- Internal chat moves show a noninteractive floating row with the chat title,
  tracking the pointer directly without an interpolation animation. Cancel it
  when the drag ends, its source disappears, the chat changes or a modal opens.
  Native file coordinates must be converted from the platform's actual units
  using the native viewport and CSS viewport, not a shared DPR assumption.
- Draft, user and assistant attachments share one compact card: thumbnail,
  filename, file type/size and an inset icon action. User attachments precede
  the message bubble; assistant attachments follow the response before its
  timestamp/actions. Previews use the common modal and load file contents only
  when needed; an unsupported type gets an explicit fallback, never an active
  HTML document.
- Secondary actions inside clickable catalog cards reveal on hover or keyboard
  focus without changing the row layout. Keep them visible while their menu is
  open and on touch devices. Their own hover must stand apart from the hovered
  card surface. Read-only status markers remain visible.
- Nested lists/disclosures keep their left hierarchy and extend to the parent's
  right edge. Project-chat titles align with the project's title after its icon.
  Keep the main page-navigation rail spaced separately from contiguous lists.
- Dialog title and actions share one centred title row; descriptions belong
  below it. Switch thumbs slide between states, respecting reduced motion.
- Toast text, status icon and dismiss control align on the first line, including
  multiline errors. Desktop and shared chat use the same icon sizing; clamped
  text has no vertical padding that could expose an extra line in WebKit.
- Horizontal tabs use the shared `Tabs` container: a distinct inset surface,
  one measured selection highlight sliding horizontally between buttons, and
  a single scrollable row on narrow screens. Tablist keyboard navigation,
  first placement, font changes and reduced motion are handled centrally.
- Keep layout centring independent from press/presence transforms. Scroll
  overlays follow moving surface geometry, including the frame in which a
  transform ends and its fixed-position containing block changes.
- Inputs and selects have a visible neutral edge. Focus animates an inset
  high-contrast outline in the same bounds, without shifting the layout.
- Dialog backdrops darken the underlying page. Disabled sections dim their
  content and retain the existing explanatory overlay and unlock action.
- Keep motion brief, with `prefers-reduced-motion` respected. Loading uses the
  shared stationary 3×3 block matrix, with a diagonal brightness sweep every
  1.2 seconds. It inherits the neutral foreground (including on-accent button
  contrast); reduced motion shows a static matrix. Preserve each context's
  existing icon dimensions and keep its inner SVG fitted to that slot.
- Preserve scrolling, clipping, focus trapping, keyboard navigation, native
  resizing and mobile keyboard behavior when changing appearance.
- Chat scrolling has explicit reading, following and jumping modes. Only user
  input (wheel, touch, keyboard or scrollbar intent) releases end-follow; layout
  and measurement notifications cannot cancel it. A forward gesture reaching the
  actual end, an explicit end jump or sending a message resumes it. The end jump
  is instant and settles against measured rows; native smooth scrolling across
  estimated virtual rows leaves unmeasured ranges. Reflow preserves the reader's
  anchor, and virtualization keeps the full history's scroll range available.
- Segmented resource bars use a thin inset separator between System and
  hStudio only when both portions are nonzero. The separator does not add a gap
  to the layout or change the percentages.

## Checking a change

Check both themes, a narrow and wide desktop window, and remote chat on a
phone-sized viewport. Include populated and empty lists, long file/model names,
selectors with descriptions/custom values, disabled states, code, tool output,
notifications and dialogs. Inspect actual layout and focus behavior in Chromium
and WebKit, alongside TypeScript/tests and both frontend builds. Shared styles
must not depend on an installed font, external asset CDN or a particular OS.
