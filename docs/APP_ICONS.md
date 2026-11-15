# Application icons

`assets/mark.svg` is the shared vector artwork. The generator derives
`assets/icon.svg` with a solid orange foreground `h`, no outline, and the
existing background and depth. Generate desktop resources with:

```sh
npm run icons:generate
```

The script uses the installed Tauri SVG renderer, runs on all three supported
platforms and does not need additional image tools. It writes the tracked PNG,
ICO and ICNS assets; generated application packages remain outside Git. The
desktop and remote-chat logos share the same orange foreground artwork, with
only the gray back layer adapted for light surfaces.

## Optical sizing

The previous icon filled the entire canvas, which made the macOS Dock icon look
larger than neighbouring applications. The resources now leave transparent
margins around the complete existing artwork, including its rounded background.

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
