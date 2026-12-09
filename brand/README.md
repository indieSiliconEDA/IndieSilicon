# Brand assets

**Motto: "Chip design for everyone."** It is set in `make_assets.py` (`MOTTO`) and appears on `og-image.png` and
`youtube-banner.png`. Positioning and the claims it must not make: `docs/adr/023-positioning-chip-design-for-everyone.md`.

The logo is three EUV rays falling on a die on a silicon wafer. `logo-original.png` is the artwork as drawn
(white lines on black). Everything else is generated from it by `make_assets.py`, which redraws the artwork as
vectors from measurements of the original (so it scales and can take any colour).

| File | Use |
|---|---|
| `logo-mark.svg` | The mark in the surrounding text colour (`currentColor`). Docs, print, one-colour uses. |
| `logo-teal.svg` | The mark in brand colours (teal rays, grey wafer, white die) for dark backgrounds. |
| `logo-small.svg` | Bold two-ray drawing in `currentColor` for 16 to 48 px (the fine lines vanish at those sizes). |
| `favicon.svg` | Bold drawing in brand colours; browser tab icon. |
| `icon-1024.png` | App icon master (dark tile, rounded corners). `icon-bold-16/24/32/48.png` and `icon-medium-64.png` are the small sizes. |
| `og-image.png` | 1200 x 630 social card (GitHub social preview, website, link previews). |
| `youtube-avatar.png`, `youtube-banner.png` | Channel picture (800 px) and banner (2560 x 1440, text sits in the safe area). |

Colours: teal `#5eead4`, wafer grey `#a9b5bd`, die white `#e6edf1`, background `#0b0f12`. Fonts: Inter (wordmark),
JetBrains Mono (taglines), both OFL.

Rebuild: `python brand/make_assets.py` (needs Microsoft Edge; set `INDIE_FONT_DIR` if `app/node_modules` is elsewhere).
`--social-only` redraws just `og-image.png` and `youtube-banner.png` (after changing the motto, also copy `og-image.png` to `website/public/`).
App icons: `cd app && npx tauri icon ../brand/icon-1024.png -o src-tauri/icons`, then replace `32x32.png`, `Square30x30Logo.png`,
`Square44x44Logo.png` and the small frames of `icon.ico` with the bold renders (see the git history of this folder for the exact
commands; `make_assets.write_ico` writes the ico). The in-app mark is `app/src/ui/Logo.tsx` (same drawing, theme colours).
