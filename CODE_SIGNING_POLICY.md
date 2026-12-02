# Code signing policy

**Status:** the Windows installer is not signed yet. We are applying to the SignPath Foundation for free code
signing for open-source projects. Until the application is approved, releases are unsigned and Windows shows an
"unknown publisher" warning. Every release carries a `SHA256SUMS` file so you can check what you downloaded.

When signing is in place, this page describes how it works.

## Attribution
Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

## What is signed
- The Windows installer (`IndieSilicon-<version>-windows-x64-setup.exe`) and the programs inside it
  (`indie-app.exe`, `indie.exe`).
- Only artifacts built from this repository by the release workflow (`.github/workflows/release.yml`) on a
  GitHub-hosted runner, from a tagged commit. Nothing built on a developer machine is signed.

## Roles
- **Committers and reviewers:** the maintainers of the `indieSiliconEDA` organization on GitHub.
- **Approvers of signing requests:** the organization owners. A signing request is approved by a person after
  the release draft has been checked.
- All maintainers use multi-factor authentication on GitHub (and on SignPath once the project is set up).

## Privacy
IndieSilicon does not send your designs or any usage data to us or to SignPath. The only network requests it
makes are the ones you start: downloading tools and models you choose, and the optional AI assistant with your
own key. See the README and the documentation for details.

## Reporting a problem with a signed build
Open an issue in this repository. If you think a signed file is malicious or was not built from this source,
say so in the title and we will respond first.
