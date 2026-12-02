// Non-fatal build report: which download cards will be disabled, and why. Never exits non-zero.
import { siteConfig } from "../src/site.config.ts";
import { isPlaceholderRepo, resolveCard } from "../src/lib/downloads.ts";
import { readFileSync } from "node:fs";

const release = JSON.parse(readFileSync(new URL("../src/release.generated.json", import.meta.url), "utf8"));
const warn = (m) => console.warn(`check:links warning: ${m}`);

if (isPlaceholderRepo(siteConfig.repo)) warn(`repo is "${siteConfig.repo}" (a placeholder): no GitHub, release or download link will render. Set \`repo\` in src/site.config.ts.`);
for (const t of siteConfig.downloads.filter((d) => d.enabled)) {
  const c = resolveCard(siteConfig, release, t);
  if (!c.live) warn(`${t.id}: rendered disabled ("Not released yet"). Needs a real repo and size + sha256 (run \`npm run sync:release\` after publishing the release v${siteConfig.version}).`);
  else console.log(`check:links ok: ${t.id} -> ${c.url}`);
}
if (!siteConfig.links.docs && isPlaceholderRepo(siteConfig.repo)) warn("no docs link: set links.docs or a real repo.");
if (!siteConfig.siteUrl) warn("siteUrl is empty: no canonical link, sitemap.xml or absolute Open Graph image URL in this build.");
