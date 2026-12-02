import { useEffect, useState } from "react";
import { Apple, Download, MonitorSmartphone, Terminal } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { siteConfig } from "../site.config.ts";
import releaseJson from "../release.generated.json";
import { formatSize, releaseUrls, resolveCard } from "../lib/downloads.ts";
import type { CardState, ReleaseData } from "../lib/downloads.ts";
import { currentOs } from "../lib/os.ts";
import type { Os } from "../lib/os.ts";
import { CopyButton } from "./Hero.tsx";
import { SectionHead } from "./Sections.tsx";
import { ext } from "./Nav.tsx";

const ICON: Record<string, LucideIcon> = { windows: MonitorSmartphone, linux: Terminal, macos: Apple };
const release = releaseJson as ReleaseData;

export const cards = (): CardState[] => siteConfig.downloads.map((t) => resolveCard(siteConfig, release, t));

function Card({ c, here }: { c: CardState; here: boolean }) {
  const t = c.target;
  const Icon = ICON[t.os] ?? Download;
  const v = siteConfig.version;
  const sub = (s: string) => s.replaceAll("{version}", v);
  const muted = !t.enabled;
  return (
    <article id={t.id} className="box flex flex-col" style={{ ...(here ? { borderColor: "var(--teal)", background: "var(--surface-2)" } : null), ...(muted ? { opacity: 0.85 } : null) }} aria-labelledby={`${t.id}-h`}>
      <div className="flex items-start justify-between gap-2">
        <Icon size={28} aria-hidden className={muted ? "text-subtle" : "text-tealstrong"} />
        {here && <span className="chip" style={{ borderColor: "var(--teal)" }}>Your system</span>}
        {muted && <span className="chip">Coming later</span>}
      </div>
      <h3 id={`${t.id}-h`} className="mb-0 mt-3 text-lg font-semibold">
        {t.name}
      </h3>
      <p className="m-0 text-sm text-muted">{t.kind}</p>

      {c.live ? (
        <>
          <dl className="m-0 mt-4 grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-sm">
            <dt className="text-subtle">Version</dt>
            <dd className="m-0 font-mono">{v}</dd>
            <dt className="text-subtle">Size</dt>
            <dd className="m-0 font-mono">{formatSize(c.size)}</dd>
            <dt className="text-subtle">SHA-256</dt>
            <dd className="m-0 break-all font-mono text-xs leading-5">{c.sha256}</dd>
          </dl>
          <div className="mt-2">
            <CopyButton text={c.sha256} label={`Copy the SHA-256 of ${t.name}`} />
          </div>
          {/* Same tab, no target: the browser starts the download. */}
          <a href={c.url} className="btn btn-primary mt-4" download>
            <Download size={18} aria-hidden /> Download<span className="sr-only"> for {t.name}</span>
          </a>
        </>
      ) : t.enabled ? (
        <>
          <p className="mb-0 mt-4 text-sm text-muted">Version {v}. The release assets are not published yet, so there is nothing to download.</p>
          <span className="btn mt-4" aria-disabled="true" role="link">
            Not released yet
          </span>
        </>
      ) : (
        <p className="mb-0 mt-4 text-sm text-muted">No build yet. It is on the list, with no date.</p>
      )}

      {t.enabled && (
        <div className="mt-5 space-y-3 border-t pt-4 text-sm" style={{ borderColor: "var(--line)" }}>
          <div>
            <h4 className="m-0 text-xs font-semibold uppercase tracking-wider text-subtle">Requirements</h4>
            <ul className="mb-0 mt-1 list-disc space-y-1 pl-5 text-muted">
              {t.requirements.map((r) => (
                <li key={r}>{r}</li>
              ))}
            </ul>
          </div>
          <div>
            <h4 className="m-0 text-xs font-semibold uppercase tracking-wider text-subtle">Install</h4>
            {t.install.map((s) => (s.startsWith("sudo ") ? <pre key={s} tabIndex={0} className="code mb-0 mt-1 whitespace-pre-wrap break-all">{sub(s)}</pre> : <p key={s} className="mb-0 mt-1 text-muted">{sub(s)}</p>))}
          </div>
        </div>
      )}
    </article>
  );
}

function Verify() {
  const first = cards().find((c) => c.live);
  const win = first && first.live ? first.file : `IndieSilicon-${siteConfig.version}-windows-x64-setup.exe`;
  const rpm = `IndieSilicon-${siteConfig.version}-linux-x86_64.rpm`;
  return (
    <details className="box mt-6">
      <summary className="cursor-pointer text-base font-semibold">Verify your download</summary>
      <div className="mt-4 grid gap-4 text-sm md:grid-cols-2">
        <div>
          <p className="mt-0 text-muted">Windows (PowerShell). The hash must equal the SHA-256 on the card, and the line for this file in SHA256SUMS on the release.</p>
          <pre tabIndex={0} className="code overflow-x-auto">{`Get-FileHash .\\${win} -Algorithm SHA256`}</pre>
        </div>
        <div>
          <p className="mt-0 text-muted">Fedora. Put the .rpm and SHA256SUMS in one folder, then run:</p>
          <pre tabIndex={0} className="code overflow-x-auto">{`sha256sum -c --ignore-missing SHA256SUMS\n# expected: ${rpm}: OK`}</pre>
        </div>
      </div>
    </details>
  );
}

export function Downloads() {
  const [os, setOs] = useState<Os>("other");
  useEffect(() => setOs(currentOs()), []);
  const urls = releaseUrls(siteConfig);
  const list = cards();
  const highlight = (t: CardState["target"]) => t.enabled && t.os === os;
  return (
    <section id="download" className="section" aria-labelledby="download-title">
      <div className="wrap">
        <SectionHead id="download-title" eyebrow="Download" title={`IndieSilicon ${siteConfig.version}, preview.`} lead="Downloads come from GitHub Releases. Each release carries a SHA256SUMS file. The Windows installer is not signed yet." />
        <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
          {list.map((c) => (
            <Card key={c.target.id} c={c} here={highlight(c.target)} />
          ))}
        </div>
        <Verify />
        <p className="mt-6 flex flex-wrap gap-x-6 gap-y-2 text-sm">
          {urls ? (
            <>
              <a className="link" href={urls.notes} {...ext}>
                Release notes for v{siteConfig.version}<span className="sr-only"> (opens in a new tab)</span>
              </a>
              <a className="link" href={urls.all} {...ext}>
                All releases<span className="sr-only"> (opens in a new tab)</span>
              </a>
            </>
          ) : (
            <span className="text-muted">Release links appear here once the repository address is set.</span>
          )}
        </p>
      </div>
    </section>
  );
}
