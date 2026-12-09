import { siteConfig } from "../site.config.ts";
import { githubUrl, releaseUrls } from "../lib/downloads.ts";
import { Mark, Wordmark } from "./Logo.tsx";
import { docsUrl, ext } from "./Nav.tsx";

type Item = { label: string; href: string; external?: boolean };

export function Footer() {
  const gh = githubUrl(siteConfig.repo);
  const rel = releaseUrls(siteConfig);
  const docs = docsUrl();
  const { youtube, discord, email } = siteConfig.links;
  const cols: { title: string; items: Item[] }[] = [
    {
      title: "Product",
      items: [
        { label: "Features", href: "#features" },
        { label: "Pipeline", href: "#pipeline" },
        { label: "The app", href: "#gallery" },
        { label: "Download", href: "#download" },
      ],
    },
    {
      title: "Resources",
      items: [
        ...(docs ? [{ label: "Documentation", href: docs, external: true }] : []),
        ...(rel ? [{ label: "Releases", href: rel.all, external: true }] : []),
        { label: "FAQ", href: "#faq" },
      ],
    },
    {
      title: "Community",
      items: [
        ...(gh ? [{ label: "GitHub", href: gh, external: true }] : []),
        ...(siteConfig.showYoutube && youtube ? [{ label: "YouTube", href: youtube, external: true }] : []),
        ...(discord ? [{ label: "Discord", href: discord, external: true }] : []),
        ...(email ? [{ label: email, href: `mailto:${email}` }] : []),
      ],
    },
  ];
  return (
    <footer className="border-t" style={{ borderColor: "var(--line)", background: "var(--surface-1)" }}>
      <div className="wrap grid gap-10 py-12 md:grid-cols-[1.4fr_1fr_1fr_1fr]">
        <div>
          <div className="flex items-center gap-2">
            <Mark size={36} />
            <Wordmark className="text-xl" />
          </div>
          <p className="mt-3 max-w-xs text-sm text-muted">{siteConfig.tagline} Learning PDKs are predictive and not manufacturable.</p>
        </div>
        {cols.map((c) =>
          c.items.length ? (
            <nav key={c.title} aria-label={c.title}>
              <h2 className="m-0 mb-3 text-sm font-semibold">{c.title}</h2>
              <ul className="m-0 list-none space-y-2 p-0 text-sm">
                {c.items.map((i) => (
                  <li key={i.label}>
                    <a href={i.href} className="text-muted no-underline hover:text-fg" {...(i.external ? ext : {})}>
                      {i.label}
                      {i.external && <span className="sr-only"> (opens in a new tab)</span>}
                    </a>
                  </li>
                ))}
              </ul>
            </nav>
          ) : (
            <div key={c.title} aria-hidden />
          ),
        )}
      </div>
      <div className="border-t" style={{ borderColor: "var(--line)" }}>
        <div className="wrap flex flex-col gap-1 py-4 text-xs text-subtle sm:flex-row sm:justify-between">
          <p className="m-0">Apache-2.0. Site layout and effects adapted from hak3r (MIT).</p>
          <p className="m-0">
            Version {siteConfig.version} · built {__BUILD_DATE__}
          </p>
        </div>
      </div>
    </footer>
  );
}
