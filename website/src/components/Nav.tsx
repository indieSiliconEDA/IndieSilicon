import { useState } from "react";
import { Code, Menu, Moon, Sun, X } from "lucide-react";
import { siteConfig } from "../site.config.ts";
import { githubUrl } from "../lib/downloads.ts";
import type { Theme } from "../lib/theme.ts";
import { Mark, Wordmark } from "./Logo.tsx";

/** Docs link from the config, else the repo's site/ folder, else nothing (never a dead link). */
export function docsUrl(): string | null {
  const gh = githubUrl(siteConfig.repo);
  return siteConfig.links.docs || (gh ? `${gh}/tree/main/site` : null);
}
export const ext = { target: "_blank", rel: "noopener noreferrer" } as const;

export function Nav({ theme, onToggle }: { theme: Theme; onToggle: () => void }) {
  const [open, setOpen] = useState(false);
  const gh = githubUrl(siteConfig.repo);
  const docs = docsUrl();
  const items = [
    { href: "#features", label: "Features" },
    { href: "#pipeline", label: "Pipeline" },
    { href: "#local-ai", label: "Local AI" },
    { href: "#pdks", label: "PDKs" },
    { href: "#download", label: "Download" },
  ];
  const link = "rounded-md px-3 py-2 text-sm text-muted no-underline hover:text-fg";
  return (
    <header className="sticky top-0 z-40 border-b backdrop-blur" style={{ borderColor: "var(--line)", background: "color-mix(in srgb, var(--surface-0) 88%, transparent)" }}>
      <div className="wrap flex h-16 items-center justify-between gap-3">
        <a href="#top" className="flex items-center gap-2 no-underline" aria-label={`${siteConfig.name}, home`}>
          <Mark size={32} />
          <Wordmark />
        </a>
        <nav aria-label="Main" className="hidden items-center gap-1 md:flex">
          {items.map((i) => (
            <a key={i.href} href={i.href} className={link}>
              {i.label}
            </a>
          ))}
          {docs && (
            <a href={docs} className={link} {...ext}>
              Docs<span className="sr-only"> (opens in a new tab)</span>
            </a>
          )}
          {gh && (
            <a href={gh} className={link} {...ext}>
              GitHub<span className="sr-only"> (opens in a new tab)</span>
            </a>
          )}
        </nav>
        <div className="flex items-center gap-2">
          <button type="button" className="btn !min-h-10 !px-3" onClick={onToggle} aria-label={theme === "dark" ? "Switch to the light theme" : "Switch to the dark theme"}>
            {theme === "dark" ? <Sun size={18} aria-hidden /> : <Moon size={18} aria-hidden />}
          </button>
          <a href="#download" className="btn btn-primary !min-h-10 hidden sm:inline-flex">
            Download
          </a>
          <button type="button" className="btn !min-h-10 !px-3 md:hidden" aria-expanded={open} aria-controls="mobile-nav" aria-label={open ? "Close the menu" : "Open the menu"} onClick={() => setOpen(!open)}>
            {open ? <X size={18} aria-hidden /> : <Menu size={18} aria-hidden />}
          </button>
        </div>
      </div>
      {open && (
        <nav id="mobile-nav" aria-label="Mobile" className="wrap flex flex-col gap-1 pb-4 md:hidden">
          {items.map((i) => (
            <a key={i.href} href={i.href} className={link} onClick={() => setOpen(false)}>
              {i.label}
            </a>
          ))}
          {docs && (
            <a href={docs} className={link} {...ext}>
              Docs<span className="sr-only"> (opens in a new tab)</span>
            </a>
          )}
          {gh && (
            <a href={gh} className={`${link} inline-flex items-center gap-2`} {...ext}>
              <Code size={16} aria-hidden /> GitHub<span className="sr-only"> (opens in a new tab)</span>
            </a>
          )}
        </nav>
      )}
    </header>
  );
}
