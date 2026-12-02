# IndieSilicon website

A static one-page site: what IndieSilicon is, a real terminal replay, the five stages, screenshots, and download cards for
Windows x64 and Fedora x86_64. React 18, TypeScript, Vite and Tailwind CSS. No analytics, no cookies, no external requests
(fonts and icons are bundled). Layout and effects adapted from Dan-Duran/hak3r (MIT), see `NOTICE.md`.

## Commands

```sh
npm ci                 # exact versions from package-lock.json
npm run dev            # dev server
npm run typecheck && npm run lint && npm test
npm run build          # tsc, vite build -> dist/, then a non-fatal link report
npm run preview        # serve dist/ locally
npm run sync:release   # owner only: read sizes and SHA-256 from the GitHub release (see below)
npm run check:browser  # headless Edge: axe (WCAG 2.2 AA), other-origin requests, CSP errors, overflow, screenshots
```

`check:browser` needs Microsoft Edge and a server on `http://localhost:4173` (`npx vite preview --port 4173 --strictPort`).
Stop the server afterwards. Screenshots go to `--out` (default a folder on F:), the Edge profile is deleted at the end.

## Gallery screenshots

The gallery images in `public/assets/` are WebP (quality 80, 1440x900 CSS px, device scale 1) of the real desktop app, made by
`node scripts/site-shots.mjs` in `app/` (see `docs/status/W10-site-shots.md` for the command, what is a live run and what is a stored sample run).
To change a shot: edit `shots` in `src/content.ts` (id, label, file, alt text, caption). Files are `<file>-dark.webp` and `<file>-light.webp`; they are lazy-loaded.
`signoff-*.webp` is only used by the hero (taken from the app's test fixtures, Learning PDK banner).

## The one config file: `src/site.config.ts`

| Field | What to set |
|---|---|
| `repo` | GitHub `owner/name`. While it is the placeholder `OWNER/REPO`, no link to GitHub, releases or downloads is rendered, and download buttons show "Not released yet". |
| `version` | Release version, without `v`. The tag is `v<version>`. |
| `downloads[]` | One entry per target: `file` (release asset name, `{version}` is replaced), `enabled`, requirements, install steps. Optional `size` and `sha256` override the release data. |
| `siteUrl` | Public URL of the site. Fills the canonical link, `sitemap.xml`, `robots.txt` and the absolute Open Graph image URL. Empty: those are left out. |
| `links.docs`, `links.youtube`, `links.discord` | Optional. Docs falls back to `<repo>/tree/main/site`. YouTube also needs `showYoutube: true`. |
| `tapeoutProven` | Keep `false` until a chip made with IndieSilicon has been manufactured. `true` adds one sentence to the FAQ. |

Counts shown in the numbers strip (31 commands, 21 agent tools, 8 PDKs) live in `src/content.ts` with their sources. Update them when the CLI changes.

## Release downloads (GitHub Releases only)

The download URL is `https://github.com/<repo>/releases/download/v<version>/<file>`. Expected assets:
`IndieSilicon-<version>-windows-x64-setup.exe`, `IndieSilicon-<version>-linux-x86_64.rpm` and `SHA256SUMS`
(the release workflow uploads them; check `docs/install.md` when it exists).

1. Publish the release `v<version>` in a **public** repository (a private repo's assets need a login, so the links would not work for visitors).
2. Set `repo` and `version` in `src/site.config.ts`.
3. `npm run sync:release`. It runs on your machine at build time, asks the public GitHub REST API for the release, and writes `src/release.generated.json`
   (sizes from the assets, SHA-256 from `SHA256SUMS`). It fails with a clear message when the release or an asset does not exist.
4. `npm run build`. A card is live only when the repo is real and size and SHA-256 are known; otherwise it is disabled. The built site never calls GitHub: the only request is the visitor's click on a download.

## Deploy

`npm run build` writes a static `dist/`. Asset paths are relative (`base: './'`), so it works at the root or under a sub-path.
It must be served over http(s) (module scripts do not load from `file://`). Nothing here deploys or pushes anything.

- **GitHub Pages:** publish `dist/` (for example with an Actions workflow using `actions/upload-pages-artifact` and `actions/deploy-pages`). `404.html` is picked up automatically.
- **Netlify / Cloudflare Pages:** build command `npm run build`, publish directory `dist`, base directory `website`.
- **Any static host:** copy `dist/`.

The page carries a Content-Security-Policy meta tag (`default-src 'self'`, no inline scripts, `connect-src 'none'`). Hosts that can send headers may add the same policy as a header plus `frame-ancestors 'none'`.
