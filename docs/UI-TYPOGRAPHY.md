# Interface typography

The shared scale lives in `src/typography.css`. Desktop pages, dialogs and remote
chat use the locally bundled **Fira Code Variable** through `--font-ui` and
`--font-mono`. No font installation or network request is required. See
[UI-ASSETS.md](UI-ASSETS.md) for attribution and [UI-DESIGN-SYSTEM.md](UI-DESIGN-SYSTEM.md)
for reusable surfaces and spacing.

| Role | Size | Use |
| --- | --- | --- |
| `--font-micro` | 11px | Timestamps, compact badges, secondary dashboard labels and resource legends |
| `--font-caption` | 11.5px | Captions, field help and compact buttons |
| `--font-support` | 11.5px | Supporting descriptions, secondary values and catalog summaries |
| `--font-code` | 11.5px | Logs, code previews, paths and connection commands |
| `--font-control` | 12px | Controls, labels, list rows and selectors |
| `--font-body` | 12px | General reading text and dialog explanations |
| `--font-chat` | 13px | Chat prose, intermediate responses and final answers |
| `--font-card-title` | 13px | Card headings |
| `--font-section-title` | 14px | Section and sidebar headings |
| `--font-dialog-title` | 16px | Dialog and manual section headings |
| `--font-title` | 18px | Focused empty/unavailable screens |
| `--font-page-title` | 21px | Page headings |
| Metric tokens | 22–28px | Dashboard numerical readouts |
| `--font-mobile-input` | 16px | Touch-device text entry, avoiding mobile focus zoom |

Use weight as well as size to distinguish adjacent roles. The variable font
provides intermediate weights without synthetic bold:

| Token | Weight | Use |
| --- | --- | --- |
| `--weight-light` | 350 | Help, descriptions, timestamps and secondary metadata |
| `--weight-regular` | 400 | Prose, input values and ordinary menu items |
| `--weight-medium` | 500 | Field labels, model/plugin identifiers, short actionable labels and primary values |
| `--weight-heading` | 550 | Page, section, card and dialog headings |
| `--weight-strong` | 600 | Explicit emphasis, including Markdown bold |

For example, a catalog title uses 12px/500 and its description 11.5px/350.
A card heading uses 13px/550 and its description 11.5px/350. Field labels use
12px/500, field values 12px/400 and field help 11.5px/350. Chat prose uses
13px/400; reasoning uses 12px/350, while timestamps use 11px/350.
Descriptions retain their normal contrast; lighter weight does not mean lower
opacity. Errors and important status messages keep their readable weight and
semantic color.

Line height is 1.3 for compact controls, 1.45 for supporting text and 1.5 for
body/chat prose. Code uses the same monospace family and preserves whitespace.
Markdown headings remain relative to their reading context. Inline code and
Markdown tables have an 11px floor, including inside skill/plugin readers.
Avoid negative letter spacing in monospace text.

Keep field labels distinct from the control itself. Labels retain their
accessible associations without forwarding click or hover animations to a
selector. Dialog explanations use body text; field help stays caption-sized.

Do not shrink text to repair an individual layout. Wrap, truncate an identifier
with an available full-value detail, or scroll where appropriate. Keep the
smallest UI text at 11px and mobile text entry at 16px. The compact desktop scale
does not change the size of controls, their hit areas or their mobile rules.
Type hierarchy never replaces sufficient contrast in either theme.

Font size and font metrics are separate. The monospace Fira Code family uses
more horizontal space than the earlier system UI font at the same CSS size.
The compact scale is shared throughout the app rather than reduced ad hoc on
specific pages.
