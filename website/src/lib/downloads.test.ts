import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
import { siteConfig } from "../site.config.ts";
import type { SiteConfig } from "../site.config.ts";
import { assetName, formatSize, formatUpdated, githubUrl, isPlaceholderRepo, parseSha256Sums, releaseUrls, resolveCard } from "./downloads.ts";
import type { ReleaseData } from "./downloads.ts";
import { detectOs } from "./os.ts";
import { Footer } from "../components/Footer.tsx";

const SHA = "a".repeat(64);
const empty: ReleaseData = { tag: null, repo: null, assets: {} };
const placeholder: SiteConfig = { ...siteConfig, repo: "OWNER/REPO" };
const real: SiteConfig = { ...siteConfig, repo: "acme/indiesilicon", version: "1.2.3" };
const win = real.downloads[0];
const winFile = "IndieSilicon-1.2.3-windows-x64-setup.exe";
const data: ReleaseData = { tag: "app-1.2.3", repo: "acme/indiesilicon", assets: { [winFile]: { size: 1234567, sha256: SHA } } };

describe("repo and URLs", () => {
  it("treats the placeholder and malformed repos as placeholders", () => {
    for (const r of ["OWNER/REPO", "owner/anything", "", "noslash", "a/b/c", "a b/c"]) expect(isPlaceholderRepo(r), r).toBe(true);
    expect(isPlaceholderRepo("acme/indiesilicon")).toBe(false);
  });
  it("builds GitHub Releases URLs from repo, version and file", () => {
    expect(githubUrl("acme/indiesilicon")).toBe("https://github.com/acme/indiesilicon");
    const u = releaseUrls(real)!;
    expect(u.download(winFile)).toBe("https://github.com/acme/indiesilicon/releases/download/app-1.2.3/IndieSilicon-1.2.3-windows-x64-setup.exe");
    expect(u.notes).toBe("https://github.com/acme/indiesilicon/releases/tag/app-1.2.3");
    expect(u.all).toBe("https://github.com/acme/indiesilicon/releases");
    expect(assetName(win, "1.2.3")).toBe(winFile);
  });
  it("builds no URLs for a placeholder repo", () => {
    expect(githubUrl(placeholder.repo)).toBeNull();
    expect(releaseUrls(placeholder)).toBeNull();
  });
});

describe("resolveCard", () => {
  it("is live with a real repo and release data", () => {
    const c = resolveCard(real, data, win);
    expect(c.live && c.url).toBe(`https://github.com/acme/indiesilicon/releases/download/app-1.2.3/${winFile}`);
    expect(c.live && c.size).toBe(1234567);
  });
  it("is live from the target's own size and sha256", () => {
    expect(resolveCard(real, empty, { ...win, size: 10, sha256: SHA.toUpperCase() }).live).toBe(true);
  });
  it("is disabled without size or sha256, with bad hashes, or with release data for another tag or repo", () => {
    expect(resolveCard(real, empty, win)).toMatchObject({ live: false, reason: "not-released" });
    expect(resolveCard(real, empty, { ...win, size: 10, sha256: "xyz" }).live).toBe(false);
    expect(resolveCard(real, { ...data, tag: "v0.0.1" }, win).live).toBe(false);
    expect(resolveCard(real, { ...data, repo: "other/repo" }, win).live).toBe(false);
  });
  it("never renders a placeholder repo as live, even with complete data", () => {
    const full = { ...win, size: 10, sha256: SHA };
    expect(resolveCard(placeholder, empty, full).live).toBe(false);
    expect(resolveCard(placeholder, { tag: "app-0.1.0", repo: "OWNER/REPO", assets: {} }, full).live).toBe(false);
  });
  it("keeps disabled targets as coming later", () => {
    const later = real.downloads.filter((t) => !t.enabled);
    expect(later.length).toBeGreaterThan(0);
    for (const t of later) expect(resolveCard(real, data, t)).toMatchObject({ live: false, reason: "coming-later" });
  });
  it("shipped config: every enabled target is live or disabled, and the live ones have url, sha256 and size", () => {
    for (const t of siteConfig.downloads) {
      const c = resolveCard(siteConfig, empty, t);
      if (c.live) {
        expect(c.url).toMatch(/^https:\/\/github\.com\//);
        expect(c.sha256).toHaveLength(64);
        expect(c.size).toBeGreaterThan(0);
      }
    }
  });
  it("offers only what is published: the Windows installer", () => {
    expect(siteConfig.downloads.filter((t) => t.enabled).map((t) => t.id)).toEqual(["windows-x64"]);
  });
});

describe("SHA256SUMS parsing and sizes", () => {
  it("reads text and binary mode lines", () => {
    const text = `${SHA}  a.exe\n${"b".repeat(64)} *b.rpm\r\nnot a line\n`;
    expect(parseSha256Sums(text)).toEqual({ "a.exe": SHA, "b.rpm": "b".repeat(64) });
  });
  it("formats sizes", () => {
    expect(formatSize(5 * 1024 * 1024)).toBe("5.0 MiB");
    expect(formatSize(3 * 1024 ** 3)).toBe("3.00 GiB");
  });
});

describe("detectOs", () => {
  it("tells the desktop systems apart (Darwin is not Windows)", () => {
    expect(detectOs("Win32", "")).toBe("windows");
    expect(detectOs("MacIntel", "Mozilla/5.0 (Macintosh)")).toBe("macos");
    expect(detectOs("Linux x86_64", "Mozilla/5.0 (X11; Fedora; Linux x86_64)")).toBe("linux");
    expect(detectOs("", "Mozilla/5.0 (Linux; Android 14)")).toBe("other");
  });
});

describe("footer", () => {
  it("links to the real repository, never a placeholder", () => {
    const html = renderToStaticMarkup(createElement(Footer));
    expect(html).toContain(`https://github.com/${siteConfig.repo}`);
    expect(html).not.toMatch(/OWNER/);
  });
});

describe("honesty", () => {
  it("keeps the tapeout claim off by default", () => {
    expect(siteConfig.tapeoutProven).toBe(false);
  });
});

describe("formatUpdated", () => {
  it("shows the asset time in UTC, and nothing for a missing or bad time", () => {
    expect(formatUpdated("2026-12-09T05:22:16Z")).toBe("9 Dec 2026, 05:22 UTC");
    expect(formatUpdated(undefined)).toBe("");
    expect(formatUpdated("not a date")).toBe("");
  });
});

import { mergeOf, toolPos } from "../components/ToolOrbit.tsx";
describe("tool diagram", () => {
  it("starts spread out, ends merged, and hides every tool inside the logo at the end", () => {
    expect(mergeOf(0)).toBe(0);
    expect(mergeOf(1)).toBe(1);
    const top = toolPos(0, 13, 0);
    expect([top.x, top.y, top.shown].map((v) => Math.round(v))).toEqual([50, 8, 1]);
    for (let i = 0; i < 13; i++) {
      const p = toolPos(i, 13, 1);
      expect([p.x, p.y, p.shown]).toEqual([50, 50, 0]);
    }
  });
});
