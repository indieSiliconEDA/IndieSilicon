// The one place that holds names, versions and URLs. Edit this file, run `npm run sync:release`, then `npm run build`.
// Nothing else in src/ contains a URL to the project, a release or a download.

export type DownloadTarget = {
  /** Stable id, used as the DOM id and in tests. */
  id: string;
  os: "windows" | "linux" | "macos";
  name: string;
  /** Short line under the name, e.g. the file kind. */
  kind: string;
  /** false renders a muted "coming later" card with no link. */
  enabled: boolean;
  /** Release asset name. `{version}` is replaced by `version`. Ignored when `enabled` is false. */
  file?: string;
  /** Optional manual values. `npm run sync:release` fills the same fields from the release, so you rarely set these. */
  size?: number;
  sha256?: string;
  requirements: string[];
  install: string[];
};

export type SiteConfig = {
  name: string;
  tagline: string;
  /** Public site URL (for the canonical link, sitemap and robots). Empty until the owner knows it. */
  siteUrl: string;
  /** GitHub `owner/name`. "OWNER/REPO" is the placeholder: no link to GitHub is rendered until it is replaced. */
  repo: string;
  version: string;
  /** Free text in the banner, e.g. "preview". */
  releaseStatus: "preview";
  downloads: DownloadTarget[];
  links: {
    /** Docs site (the mdBook in site/ once published). Empty: falls back to the repo's site/ folder, or hidden. */
    docs: string;
    youtube: string;
    discord: string;
  };
  showYoutube: boolean;
  /** Stays false until the owner has a chip that was made with IndieSilicon and manufactured. It unlocks one line in the FAQ. */
  tapeoutProven: boolean;
};

export const siteConfig: SiteConfig = {
  name: "IndieSilicon",
  tagline: "Open-source chip design from RTL to GDS.",
  siteUrl: "",
  repo: "indieSiliconEDA/IndieSilicon",
  version: "0.1.0",
  releaseStatus: "preview",
  downloads: [
    {
      id: "windows-x64",
      os: "windows",
      name: "Windows 10 / 11",
      kind: "x64 installer (.exe)",
      enabled: true,
      file: "IndieSilicon-{version}-windows-x64-setup.exe",
      requirements: ["Windows 10 or 11, 64-bit (needs WebView2, already part of Windows 11)", "Simulation and synthesis need only the tools that indie setup installs", "Place and route needs Docker Desktop or a WSL2 distro with the tools"],
      install: ["Run the installer.", "SmartScreen says \"unknown publisher\": the build is not signed yet. Check the SHA-256 below first, then choose More info, then Run anyway."],
    },
    {
      id: "fedora-x86_64",
      os: "linux",
      name: "Fedora Linux",
      kind: "x86_64 package (.rpm)",
      enabled: true,
      file: "IndieSilicon-{version}-linux-x86_64.rpm",
      requirements: ["Fedora, x86_64", "The tools run natively: indie setup installs a pinned set, or use your own", "Place and route also needs a PDK (see Getting started)"],
      install: ["sudo dnf install ./IndieSilicon-{version}-linux-x86_64.rpm"],
    },
    {
      id: "linux-other",
      os: "linux",
      name: "Other Linux",
      kind: "AppImage, .deb",
      enabled: false,
      requirements: [],
      install: [],
    },
    {
      id: "macos",
      os: "macos",
      name: "macOS",
      kind: "Apple silicon and Intel",
      enabled: false,
      requirements: [],
      install: [],
    },
  ],
  links: {
    docs: "",
    youtube: "",
    discord: "",
  },
  showYoutube: false,
  tapeoutProven: false,
};
