# ADR-022: community posts on GitHub Discussions, downloads from GitHub's counts

Status: accepted (2026-12-09).

## Context
The maintainer wants to see who builds what with IndieSilicon and how often it is downloaded, for
almost no cost. The project promises "no account, no paid tier, no telemetry" (docs/OVERVIEW.md).

## Decision
- **No telemetry.** The app sends nothing on its own. Active users are not measured.
- **Community: GitHub Discussions** on `indieSiliconEDA/IndieSilicon`, category "Show and tell". The app
  has a **Share to community** button that opens the browser on a new-discussion page with the title
  and body filled in (design name, PDK, what was finished, a few metrics). The person reads it, edits
  it and posts it with their own GitHub account, or closes the page. The body never holds a path (paths
  carry user names and folder names).
- **Downloads: GitHub's release download counts.** The docs site has a Stats page that reads the public
  releases API in the browser and shows each file's `download_count`. Installers count once they are
  published as release files; the engine release counts setups that finished.

## Consequences
- Everything is free and needs no server. Counts are only what GitHub reports, and only people who
  choose to post are seen.
- Turning Discussions on and publishing installers as release files are changes to the public repository;
  each is done only after the maintainer says so.
