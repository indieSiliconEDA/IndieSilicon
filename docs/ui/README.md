# UI quality checks (Track U, task U6a)

Two opt-in checks that need Microsoft Edge. They are not part of `scripts/check.sh` (CI and the normal check have no browser).
Both use one script, `app/scripts/ui-quality.mjs`: headless Edge over the DevTools protocol, the app served by `vite`, no Tauri,
no OS dialog. Keys are sent to the page through CDP, never to the OS. The page's stores are filled from the Rust fixtures
(`app/src/ipc/fixtures`, `app/src/features/signoff/fixtures`), so the panels run their real code.

```
cd app
npx vite --port 1461 --strictPort                 # in another terminal
node scripts/ui-quality.mjs axe                   # accessibility
node scripts/ui-quality.mjs shots                 # visual regression: compare with the baseline
node scripts/ui-quality.mjs shots --update        # visual regression: accept the new look
node scripts/ui-quality.mjs q4                    # the assistant screens (Track Q) into docs/ui/q4/, dark and light
```

Options: `--url` (default `http://localhost:1461`), `--port` (DevTools, 9361), `--profile` (temp Edge profile on F:, deleted at the end),
`--edge`, `--base` (baseline folder), `--out` (where the compare run writes its images, outside the repo). Stop `vite` by port afterwards.

## Accessibility (`axe`)
- axe-core (pinned in `app/package.json`) with the tags wcag2a, wcag2aa, wcag21a, wcag21aa, wcag22aa, in dark and light, on: Home,
  the five stages, the dock tabs (Runs, Messages, Terminal), Settings, the signoff page (learning and failing report), the command
  palette (with and without a match), and two dialogs, and the assistant screens (model line, model manager in each state, licence, download, citation, autopilot). Exit code 1 on any violation.
- A focus walk presses Tab through Design and Verify and reports a stop with no visible focus indicator, no accessible name, or a
  target under 24 px (splitters are skipped: axe judges them).
- `--review` also prints what axe could not decide ("needs review"), for example contrast over a gradient.
- Excluded from the scan: Monaco (`.monaco-editor`), xterm (`.xterm`) and iframes (Surfer). They are third-party DOM.
- Allowed findings live in `app/scripts/axe-allow.json`, each with its reason. Add one only with a reason.
- The same rules run in jsdom in `app/src/shell/a11y.test.tsx` (part of `npm test`), except `color-contrast`, which jsdom cannot compute.

## Visual regression (`shots`)
- The baseline is `docs/ui/visual/`: 13 screens in dark and light at 1360x860, about 3.3 MB (the model manager and the autopilot approval were added by Q4 in place of the shortcuts dialog). (`docs/ui/baseline/` is the older U0 record.)
- The run is made deterministic: the clock is fixed to 2026-11-30 12:00 UTC, `prefers-reduced-motion` is on, the text caret is hidden,
  fonts are awaited.
- Compare rule: a pixel is changed when any colour channel differs by more than 8 of 255 (anti-aliasing); a screen fails when more
  than 0.1 % of its pixels changed (about 1170 px), or when its size differs. A missing baseline file fails too. Two runs on the
  same machine give 0.000 %; a different Windows text rendering setting or Edge version can show small differences: re-baseline then.
- On a failure the actual images are written to `--out` (default `F:\IndieSilicon-downloads\tmp\u6a-actual`). Look at them next to
  the baseline file of the same name, and decide if the change is wanted.

### Updating the baseline
1. Make the UI change on purpose.
2. `node scripts/ui-quality.mjs shots` and read the failing screens.
3. If they are as intended: `node scripts/ui-quality.mjs shots --update`, look at the new images, and commit them with the change.
4. Keep the folder under about 3 MB. To add a screen, add it to `SCREENS` in the script and drop a less useful one.
