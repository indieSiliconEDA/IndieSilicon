// Pure logic for the download cards and for scripts/sync-release.mjs. No DOM, no React, no network.
// Imports use explicit .ts extensions so that Node can load this file directly (type stripping).
import type { DownloadTarget, SiteConfig } from "../site.config.ts";

export type ReleaseAsset = { size: number; sha256: string; updated?: string };
export type ReleaseData = { tag: string | null; repo: string | null; assets: Record<string, ReleaseAsset> };

export const PLACEHOLDER_REPO = "OWNER/REPO";
const REPO_RE = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;
const SHA_RE = /^[0-9a-f]{64}$/;

/** True when `repo` cannot be a real GitHub repository (placeholder, empty or malformed). */
export function isPlaceholderRepo(repo: string): boolean {
  return !REPO_RE.test(repo) || repo.toUpperCase() === PLACEHOLDER_REPO || repo.split("/")[0].toUpperCase() === "OWNER";
}

export const githubUrl = (repo: string): string | null => (isPlaceholderRepo(repo) ? null : `https://github.com/${repo}`);
/** App releases are tagged `app-<version>` (a `v*` tag would start the CI release workflow). */
export const tag = (version: string) => `app-${version}`;
export const assetName = (t: DownloadTarget, version: string): string | null => (t.file ? t.file.replaceAll("{version}", version) : null);

export function releaseUrls(cfg: Pick<SiteConfig, "repo" | "version">) {
  const base = githubUrl(cfg.repo);
  if (!base) return null;
  return { all: `${base}/releases`, notes: `${base}/releases/tag/${tag(cfg.version)}`, download: (file: string) => `${base}/releases/download/${tag(cfg.version)}/${encodeURIComponent(file)}` };
}

export type CardState =
  | { live: false; reason: "coming-later" | "not-released"; target: DownloadTarget }
  | { live: true; target: DownloadTarget; file: string; url: string; size: number; sha256: string; updated?: string };

/**
 * A card is live only when the repo is real, the target is enabled and the size and SHA-256 are known
 * (from the target's own fields or from the generated release data for this exact repo and tag).
 * Anything else renders disabled, so a placeholder repo can never produce a link.
 */
export function resolveCard(cfg: SiteConfig, release: ReleaseData, t: DownloadTarget): CardState {
  if (!t.enabled) return { live: false, reason: "coming-later", target: t };
  const urls = releaseUrls(cfg);
  const file = assetName(t, cfg.version);
  if (!urls || !file) return { live: false, reason: "not-released", target: t };
  const fromRelease = release.tag === tag(cfg.version) && release.repo === cfg.repo ? release.assets[file] : undefined;
  const size = t.size ?? fromRelease?.size;
  const sha256 = (t.sha256 ?? fromRelease?.sha256)?.toLowerCase();
  if (!size || size <= 0 || !sha256 || !SHA_RE.test(sha256)) return { live: false, reason: "not-released", target: t };
  return { live: true, target: t, file, url: urls.download(file), size, sha256, updated: fromRelease?.updated };
}

/** Parses a `sha256sum` style file: "<64 hex>  <name>" or "<64 hex> *<name>". Later lines win. */
export function parseSha256Sums(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of text.split(/\r?\n/)) {
    const m = /^([0-9a-fA-F]{64})\s+\*?(.+?)\s*$/.exec(line);
    if (m) out[m[2]] = m[1].toLowerCase();
  }
  return out;
}

export function formatSize(bytes: number): string {
  const mib = bytes / (1024 * 1024);
  return mib >= 1024 ? `${(mib / 1024).toFixed(2)} GiB` : `${mib.toFixed(1)} MiB`;
}

/** "9 Dec 2026, 05:22 UTC" from an ISO time; UTC so every visitor reads the same time. Empty when missing or invalid. */
export function formatUpdated(iso: string | undefined): string {
  const d = iso ? new Date(iso) : null;
  if (!d || Number.isNaN(d.getTime())) return "";
  const date = d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric", timeZone: "UTC" });
  const time = d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", hour12: false, timeZone: "UTC" });
  return `${date}, ${time} UTC`;
}
