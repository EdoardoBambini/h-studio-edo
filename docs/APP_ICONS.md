# Application icons

`assets/mark.svg` is the shared vector source. The orange `h` and silver `S`
form one continuous silhouette: their colour boundary has no groove or height
change. Sharp bevels, higher-contrast vertical material gradients, fine grain and
one contact shadow give the native icon its metallic relief. The generator adds
a dark matte tile and produces `assets/icon.svg` and `assets/icon.png`.

```sh
npm run icons:generate
```

The script uses the installed Tauri SVG renderer, runs on all three supported
platforms and needs no additional image tools. It writes the tracked PNG, ICO
and ICNS assets. Application packages remain outside Git. All raster resources
are rendered from vectors; no image-generation service or manual raster edits
are involved.

## In-app marks

`BrandMark` uses generated `assets/mark-flat.svg` and
`assets/mark-flat-light.svg` in the desktop interface and shared remote chat.
They retain the native icon’s face gradients and fine grain, with no bevels,
outer shadows or additional material opacity. The neutral finish becomes dark
on light surfaces; the orange material is retained.

Each material is clipped after filtering so the orange/silver intersections
stay sharp instead of blending through the grain filter. Orthogonal outlines
use crisp-edge rendering. The empty-chat symbol is drawn at 112px inside its
existing 180px box, avoiding a fractional rendered size. Placement opacity still
belongs to the surrounding interface, including the subdued empty-chat watermark.

The native source’s 360-unit canvas includes shadow bleed around the 280-unit
monogram. `data-monogram-view-box` records the symbol bounds used for native
optical sizing; the flat in-app marks use the tight symbol bounds directly.

## Optical sizing

The resources leave transparent margins around the complete native artwork,
including its rounded tile. The tile is normalized to a full canvas before
applying those margins. The monogram occupies 280/412 of the tile; preview
padding is not applied a second time.

| Platform/resource | Visible body |
| --- | --- |
| Windows ICO and Linux PNG | 87.5% of the canvas, a 42/48 live-area target. |
| macOS 16 px | 14 px |
| macOS 32 px | 28 px |
| macOS 64 px | 52 px |
| macOS 128 px | 104 px |
| macOS 256 px | 206 px |
| macOS 512 px | 412 px |
| macOS 1024 px | 824 px |

The small macOS sizes use a larger proportional live area for legibility. ICNS
combines these optical variants, retina representations and legacy small-size
masks. Its entries are sorted for reproducible generation.

The macOS sizing follows the Apple production-template geometry documented in
[Chromium’s macOS icon implementation](https://chromium.googlesource.com/chromium/src/+/efebdb649977730f38af9c17a2a4e53e22f02ee9/chrome/browser/web_applications/os_integration/mac/icon_utils.mm).
Windows/Linux use this project’s consistent optical target; the percentage is
not a universal OS requirement. Windows guidance uses a
[48px design grid](https://learn.microsoft.com/en-us/windows/apps/design/iconography/app-icon-design).

## Platform selection and system styling

The shared Tauri configuration uses Windows ICO and Linux PNG resources. The
macOS configuration selects `icons/macos/` PNGs and the macOS ICNS. This applies
to source and packaged builds: the macOS development context reads the ICNS,
while the default window and tray icon use the configured PNG. Updating only
one format is insufficient.

All platforms use the matte tile without a painted outer rim. macOS can add its
own highlight to the installed bundle icon; that effect is not baked into any
resource. Source launches can therefore look different from installed apps.

## About

On native macOS, `application_icon` retrieves the installed bundle’s icon
through NSWorkspace on the main thread, including its system styling. Source
runs use NSApplication’s current icon. Other platforms and failed native lookups
use `assets/icon.png`, rendered at 512px from the same SVG without platform
optical margins. The PNG fallback avoids WebKit-specific scaled SVG filter
artifacts in the small About image.

Restart the native source app after changing icons. This does not update a
separately installed older application bundle.
