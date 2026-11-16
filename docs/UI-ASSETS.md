# Interface assets

The desktop application and shared remote chat use the same locally bundled assets.
No font or interface-icon CDN is contacted at runtime.

## Type

`src/fonts.css` imports the variable Fira Code font from
`@fontsource-variable/fira-code`. Its WOFF2 files are emitted by Vite into both
application bundles. Latin, extended Latin, Greek, Cyrillic and symbol subsets
load according to the text being rendered. Unsupported characters use the
platform's font fallback.

Use `--font-ui` for interface text and `--font-mono` for code, paths and logs.
Both resolve to Fira Code. The variable font supports weights from 300 to 700,
so the same files cover labels, body text and headings.

- Typeface: [Fira Code](https://github.com/tonsky/FiraCode)
- Distribution: [Fontsource](https://fontsource.org/fonts/fira-code)
- License: [SIL Open Font License 1.1](../src-tauri/resources/licenses/Fira-Code-OFL.txt)

## Icons

`src/icons.tsx` is the single semantic interface-icon registry. It renders
Google's [Material Symbols Sharp](https://github.com/google/material-design-icons)
as local static SVG paths with three size-specific source profiles:

| Rendered CSS size | Weight | Optical size |
| --- | --- | --- |
| Compact controls and micro indicators, up to 16px | 300 | 24 |
| Standard navigation/header icons, up to 20px | 400 | 20 |
| Main rail, model illustrations and larger icons | 400 | 24 |

The outlines are part of the source path geometry, not a CSS stroke. Play and
stop use the family's filled variants. Keep normal antialiasing on curves and
diagonals; do not apply blanket `crispEdges`, stroke overlays or pixel offsets.
Weight and optical size improve legibility but do not promise pixel-perfect
edges at every zoom level or display scale.

The main navigation rail explicitly requests selected variants for Home, hChat,
Models, Extensions, User manual and Settings. API access is a section within
Home. These are the same family's official filled/inverted glyphs. The filled cube uses solid faces with
negative-space separations instead of an outline. Line-only metric icons keep
their original geometry. Other uses of each semantic icon retain their ordinary variant.

The semantic names and `data-icon` attributes stay stable, so behavior and
layout do not depend on the upstream glyph names. All rendering still produces
a direct `<svg>` with a 16px default, inherited colour, the source viewBox and
hidden/focus-disabled accessibility semantics. `src/lib/iconSizing.ts` uses one
shared `ResizeObserver` to select the profile from the actual CSS viewport size,
including responsive changes. It measures once before the first paint and only
updates the geometry when the size category changes. Hidden/zero-sized entries
are ignored, detached icons are unobserved, and there are no scroll listeners.
The observer does not use the device pixel ratio: a 24px control has the same
visual weight on a 1× monitor and a Retina display. Google exports sometimes use an
implicit 24px viewport; the generator records the equivalent explicit viewBox.

`assets/interface-icons.lock.json` pins the official upstream Git revision,
family, weights, semantic mapping and selected variants. `npm run icons:interface` is an explicit
maintainer operation that downloads only those SVGs and generates
`src/materialSymbols.ts`. Each source SVG's SHA-256 is retained in a comment.
`node scripts/generate-interface-icons.mjs --check` checks the generated paths
against that pinned upstream revision without writing them.

Normal source launches and release builds use the checked-in paths. They do not
fetch icons, download an entire icon font or depend on a third-party CDN. SVG
parsing in the generator accepts only static path geometry; the renderer does
not inject raw SVG/HTML. The shared loading indicator retains thin stationary
segments whose brightness changes in sequence.

App logos and third-party plugin/skill artwork keep their own identity.
Information graphics such as the context ring remain separate from iconography.

macOS context menus use AppKit's own SF Symbols as template `NSImage` objects.
The vector symbol representation is retained, allowing the system to render
it at the display's scale and tint selected/disabled items. These menus do not
use canvas-rasterized copies of the interface glyphs. Menu item actions and
groups still come from the same definitions as the floating web menus.

Linux native menus use GTK theme symbols where the native menu API exposes
an appropriate symbol, so GTK can resolve their artwork at the display scale.
Windows retains the Tauri native-menu path and local interface-icon bitmaps.
Temporary image handles are released after construction; submenus are
constructed explicitly so icons do not change the hierarchy.
No external image service or icon font is used.

- Source: [Material Symbols guide](https://developers.google.com/fonts/docs/material_symbols)
- License: [Apache License 2.0](../src-tauri/resources/licenses/Material-Symbols-Apache-2.0.txt)

## File previews

PDF previews use a lazily loaded [PDF.js](https://github.com/mozilla/pdf.js)
renderer and its locally bundled module worker. Only the current page is
rendered, with bounded canvas/image dimensions; PDF JavaScript, forms, links
and XFA are not activated. Neither desktop nor shared-chat previews require a
third-party viewer or upload the file to a service. The remote asset server
serves the worker as JavaScript, subject to the same local asset path checks.
The compatibility build supports older desktop WebKit JavaScript engines.
For native custom protocols, PDF.js wraps its local worker import in a blob;
the native worker policy permits that wrapper. The HTTP shared-chat policy
keeps workers restricted to the app's own origin.

- License: [Apache License 2.0](../src-tauri/resources/licenses/PDF.js-Apache-2.0.txt)

## App icon and in-app marks

`assets/mark.svg` is the shared vector source. `npm run icons:generate` derives
`assets/icon.svg`, the PNG fallback and native PNG/ICO/ICNS resources with the
established platform optical margins. The native icon has unified orange/silver
geometry, sharp metallic bevels, fine grain and a shared contact shadow over a
dark matte tile. No outer rim is painted; macOS may add its own installed-icon
highlight.

`BrandMark` uses `assets/mark-flat.svg` and `assets/mark-flat-light.svg` in the
desktop interface and remote chat. They retain the same face gradients and grain
without relief or shadows. The light variant adapts only the neutral finish.
Post-filter clipping keeps material intersections sharp. Existing placement,
opacity and layout remain controlled by the interface.

Native macOS About uses the icon returned by the system; source runs use the
application’s current icon. Other platforms and failed native lookups fall back
to `assets/icon.png`, avoiding live SVG-filter artifacts at small sizes.
Everything is generated from vector artwork without a generation service or
manual raster edits. See [application icons](APP_ICONS.md) for optical sizes,
source selection and rebuild details.
