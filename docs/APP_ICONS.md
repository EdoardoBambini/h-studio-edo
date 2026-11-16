# Application icons

`assets/mark.svg` is the shared vector artwork: an orange `h` and a silver `S`
with sharp, square relief, including the letter intersections. A shared contact
shadow, vertical material gradients and procedural grain provide the depth.
The generator derives `assets/icon.svg` with its dark textured tile. Generate
desktop resources with:

```sh
npm run icons:generate
```

The script uses the installed Tauri SVG renderer, runs on all three supported
platforms and does not need additional image tools. It writes the tracked PNG,
ICO and ICNS assets; generated application packages remain outside Git. The
desktop and remote-chat logos share this artwork and keep their existing
placement, dimensions and opacity. `assets/mark-light.svg` adapts the neutral
silver finish for light surfaces while retaining the orange `h`. Everything is
vector-based; PNGs are rendered from the SVG, without generated imagery or
manual raster edits.

The shared mark has a 360-unit canvas around its 280-unit monogram to retain
the full shadow. `data-monogram-view-box` records the symbol bounds used for
native optical sizing. `BrandMark` paints this bleed outside its unchanged
symbol box, so neither the letters nor their existing layout need to shrink.

## Optical sizing

The resources leave transparent margins around the complete artwork, including
its rounded background, so the Dock icon aligns with neighbouring applications.
The tile is normalized to a full canvas before applying these margins. The
monogram occupies 280/412 of the tile, matching the approved artwork; preview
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

The small macOS sizes have a larger proportional live area to retain legibility.
The ICNS combines these optical variants, including its retina representations
and legacy small-size masks. Entries are sorted for reproducible generation.

The macOS sizing follows the Apple production-template geometry documented in
[Chromium's macOS icon implementation](https://chromium.googlesource.com/chromium/src/+/efebdb649977730f38af9c17a2a4e53e22f02ee9/chrome/browser/web_applications/os_integration/mac/icon_utils.mm).
Windows/Linux use this project's consistent optical target; the percentage is
not a universal OS requirement. Windows guidance uses a
[48 px design grid](https://learn.microsoft.com/en-us/windows/apps/design/iconography/app-icon-design).

## Platform selection

The shared Tauri configuration uses the Windows ICO and Linux PNG sizes. The
macOS configuration overrides the icon list with `icons/macos/` PNGs and the
macOS ICNS. This applies to the source app as well as packaged builds: Tauri's
macOS development context reads the configured ICNS, while its default window
and tray icon use the configured PNG. Updating only one format is insufficient.

Restart the native source app after changing icons. This does not update the icon
of a separately installed older application bundle.

### In-app mark

`BrandMark` uses `assets/mark-flat.svg` and `assets/mark-flat-light.svg` for
desktop watermarks and shared chat. These retain the same letter geometry and
orange foreground, with a translucent neutral S and no relief, grain or shadow.
Native icons and About artwork retain the embossed finish.

### System highlight

All generated assets use the same matte tile without a painted rim, including
Windows/Linux, macOS and the About artwork. Platform optical margins remain
unchanged. macOS can add its own highlight when displaying an installed bundle;
that system effect is not baked into any resource.

About uses `assets/icon.png`, rendered from the same SVG at 512px by the icon
generator. This avoids WebKit-specific scaled SVG filter artifacts without
changing the artwork or adding platform optical margins to the About image.

The relief follows the boolean union of h and S: their colour boundary has
no groove or height change. Higher-contrast bevel gradients give the unified
shape a metallic finish. In native macOS About, `application_icon`
retrieves the current bundle icon through NSWorkspace on the main thread,
including the system appearance. Source runs use NSApplication’s current icon.
Other platforms and failed native lookups retain the bundled PNG fallback.
