# Interface typography

The shared scale lives in `src/typography.css`. Use its role tokens in desktop
pages, dialogs and remote sessions. Do not shrink typography at narrow desktop
breakpoints to make controls fit; allow wrapping, scroll or layout changes.

| Role | Size | Use |
| --- | --- | --- |
| `--font-micro` | 11px | Timestamps, compact badges, Home secondary labels/descriptions and System/hStudio legends |
| `--font-caption` | 12px | Captions, field help, compact buttons and bounded skill/plugin readers |
| `--font-support` | 12px | Supporting list descriptions, secondary values and catalog summaries |
| `--font-code` | 12px | Logs, code previews, filesystem paths and connection commands |
| `--font-control` | 13px | Controls, field labels, lists, selectors and step descriptions |
| `--font-body` | 14px | Reading text, chat messages, card headings and dialog explanations |
| `--font-section-title` | 16px | Section headings |
| `--font-dialog-title` | 18px | Dialog and manual section headings |
| `--font-title` | 20px | Focused empty/unavailable screens |
| `--font-page-title` | 25px | Page headings |
| Metric tokens | 25–34px | Dashboard numerical readouts only |
| `--font-mobile-input` | 16px | Touch-device text inputs, avoiding mobile focus zoom |

Use 1.4 line height for compact UI, 1.5 for supporting text and 1.6 for explanatory text. Code and long
chat text can retain more generous line spacing. Markdown heading and inline
code sizes remain relative to their surrounding reading text.

Direct dialog explanations use body text even when a component previously used
the `form-help` class. Field help inside an actual form stays caption-sized.
Primary field labels, action labels and instructions remain at their control/body roles.
The 11px role distinguishes supporting Home descriptions and resource legends
from the nearby 12–14px primary text; it does not shrink main controls or chat text.

This scale follows the body/caption hierarchy in
[Microsoft's Windows typography guidance](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/typography)
and [Fluent 2 typography](https://fluent2.microsoft.design/typography/), while keeping
the app's existing compact desktop controls. The app uses 12px supporting text and 11px for the compact secondary roles listed
above, following the explicit product hierarchy. Font size does not replace
the need for sufficient contrast in both themes.
