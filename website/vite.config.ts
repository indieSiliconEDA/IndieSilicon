import { defineConfig } from "vitest/config";
import type { Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { siteConfig } from "./src/site.config.ts";

const csp = [
  "default-src 'self'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self' data:",
  "font-src 'self'",
  "connect-src 'none'",
  "object-src 'none'",
  "base-uri 'self'",
  "form-action 'none'",
].join("; ");

const site = siteConfig.siteUrl.replace(/\/$/, "");
const buildDate = new Date().toISOString().slice(0, 10);

// Build-only pieces that depend on the config: CSP (it would break the dev server's HMR), canonical and
// Open Graph URLs, robots.txt, sitemap.xml and 404.html. Without a siteUrl the absolute URLs are left out.
function siteFiles(): Plugin {
  return {
    name: "site-files",
    transformIndexHtml: {
      order: "pre" as const,
      handler(html, ctx) {
        const build = !ctx.server; // no dev server context means a production build
        const abs = (path: string) => (site ? `${site}/${path}` : null);
        const ogImage = abs("og-image.png");
        const extra = [
          build ? `<meta http-equiv="Content-Security-Policy" content="${csp}" />` : "",
          site ? `<link rel="canonical" href="${site}/" />` : "",
          site ? `<meta property="og:url" content="${site}/" />` : "",
          // Social crawlers need an absolute image URL; without a site URL the card has no image rather than a wrong one.
          ogImage ? `<meta property="og:image" content="${ogImage}" /><meta name="twitter:image" content="${ogImage}" />` : "",
        ].join("\n    ");
        return html.replace("<!--site-head-->", extra).replaceAll("%NAME%", siteConfig.name).replaceAll("%TAGLINE%", siteConfig.tagline);
      },
    },
    generateBundle() {
      this.emitFile({ type: "asset", fileName: "robots.txt", source: `User-agent: *\nAllow: /\n${site ? `Sitemap: ${site}/sitemap.xml\n` : ""}` });
      if (site) {
        this.emitFile({
          type: "asset",
          fileName: "sitemap.xml",
          source: `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n  <url><loc>${site}/</loc><lastmod>${buildDate}</lastmod></url>\n</urlset>\n`,
        });
      }
      const home = site ? `${site}/` : "/";
      this.emitFile({
        type: "asset",
        fileName: "404.html",
        source: `<!doctype html>\n<html lang="en"><head><meta charset="utf-8" /><meta name="viewport" content="width=device-width, initial-scale=1" /><meta name="robots" content="noindex" /><title>Page not found - ${siteConfig.name}</title>\n<style>body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0f12;color:#e6edf1;font-family:system-ui,sans-serif}main{max-width:32rem;padding:1.5rem}a{color:#5eead4}h1{margin:0 0 .5rem}p{color:#a9b5bd}</style></head>\n<body><main><h1>Page not found</h1><p>There is nothing at this address. The ${siteConfig.name} site is a single page.</p><p><a href="${home}">Go to the home page</a></p></main></body></html>\n`,
      });
    },
  };
}

export default defineConfig({
  base: "./",
  plugins: [react(), siteFiles()],
  define: { __BUILD_DATE__: JSON.stringify(buildDate) },
  build: { outDir: "dist", emptyOutDir: true, sourcemap: false, assetsInlineLimit: 0, target: "es2022" },
  test: { environment: "node", include: ["src/**/*.test.ts"] },
});
