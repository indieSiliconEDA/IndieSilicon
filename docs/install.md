# Install IndieSilicon Studio

Download from the releases page of the repository. Builds are not code-signed (see "Code signing"
below), so Windows and macOS show a warning the first time.

| Platform | File | What it is |
|---|---|---|
| Windows 10/11, x64 | `IndieSilicon-<version>-windows-x64-setup.exe` | Installer for your user account. No administrator rights needed. |
| Fedora Linux, x86_64 | `IndieSilicon-<version>-linux-x86_64.rpm` | Package for `dnf`. |
| Debian and Ubuntu, x86_64 | `IndieSilicon-<version>-linux-x86_64.deb` | Secondary. |
| Any Linux, x86_64 | `IndieSilicon-<version>-linux-x86_64.AppImage` | Secondary. Updates itself. |
| macOS 11+, Apple silicon | `IndieSilicon-<version>-macos-arm64.dmg` | Secondary. |
| Command line only | `indie-cli-<version>-windows-x64.zip`, `indie-cli-<version>-linux-x86_64.tar.gz`, `indie-cli-<version>-macos-arm64.tar.gz` | The `indie` program, no desktop app. |
| Checksums | `SHA256SUMS` | SHA-256 of every file above. |

`<version>` is the release number, for example `0.1.0`. The desktop app and the installer contain the
`indie` command-line tool. No tools, PDKs, engine image or AI model weights are inside the installer:
the first-run wizard (or `indie setup`) downloads the tools you ask for.

Check a download:

```sh
sha256sum -c SHA256SUMS --ignore-missing          # Linux, macOS (Git Bash on Windows)
```
```powershell
(Get-FileHash .\IndieSilicon-0.1.0-windows-x64-setup.exe -Algorithm SHA256).Hash   # compare with the line in SHA256SUMS
```

## Windows

1. Run `IndieSilicon-<version>-windows-x64-setup.exe`.
2. **SmartScreen** says "Windows protected your PC" because the installer is not signed. Choose
   *More info*, then *Run anyway*. (Compare the SHA-256 first.)
3. The installer puts the app in `%LOCALAPPDATA%\IndieSilicon Studio` (your user only, no UAC prompt),
   and installs the WebView2 runtime if your Windows lacks it (Windows 11 has it).
4. It asks whether to add the `indie` command to your **PATH**. Say yes to use `indie` in any
   terminal. Only your own PATH is changed (HKCU), and uninstalling removes exactly that entry. If your
   PATH is very long (over 900 characters) the installer leaves it alone and tells you the folder to add.
5. Start *IndieSilicon Studio*. The first-run wizard opens (below).

**Uninstall:** Settings, Apps, *IndieSilicon Studio*, Uninstall. The uninstaller asks, one question
each and *No* by default, whether to also remove: the downloaded tools, the IndieSilicon engine in
WSL (only distros named `indie-engine-*`; your Ubuntu and `docker-desktop` are never touched), and
the engine image in Docker. **Your projects are never deleted.** A silent uninstall (`/S`) removes none
of the three. The same removal is available from a terminal: `indie engine uninstall-data` lists it,
`--tools`, `--wsl`, `--docker` with `--yes` do it.

## Fedora (and other rpm-based systems)

```sh
sudo dnf install ./IndieSilicon-<version>-linux-x86_64.rpm
```

`dnf` pulls the runtime packages the app needs; they are `webkit2gtk4.1` and `gtk3` (the package
requires them). Install them by hand with `sudo dnf install webkit2gtk4.1 gtk3` if you unpack the file
some other way. The package is not signed with a GPG key; if `dnf` refuses it, add `--nogpgcheck` after
checking the SHA-256. It installs:

- the desktop app, with an entry named *IndieSilicon Studio* in your application menu,
- the `indie` command in `/usr/bin` (already on your PATH, nothing to set up).

The tools: run the first-run wizard, or `indie setup` (downloads the OSS CAD Suite into
`~/.local/share/indie`, about 600 MB, 2 GB on disk). The Linux engine (OpenROAD, KLayout, PDKs) is
native on Fedora: install them yourself or use the engine Docker image (`sudo dnf install docker` or
podman-docker, then set `INDIE_DOCKER_IMAGE`). WSL does not apply.

Remove: `sudo dnf remove <package>`; find the package name with `rpm -qa | grep -i indie`. Tools and
engine data stay in your home folder; `indie engine uninstall-data --tools --yes` removes the tools
first. The rpm is built on Ubuntu 22.04 (glibc 2.35), so it runs on every current Fedora. It was not
run on Fedora by the authors of this task: the first Fedora tester should report problems.

## Debian, Ubuntu, AppImage, macOS (secondary)

- `.deb`: `sudo apt install ./IndieSilicon-<version>-linux-x86_64.deb` (needs `libwebkit2gtk-4.1-0`,
  `libgtk-3-0`; apt installs them).
- `.AppImage`: `chmod +x` it and run. It can update itself when the release has signed updates.
- `.dmg`: open it and drag the app to Applications. **Gatekeeper** blocks an unsigned app: right-click
  the app, *Open*, *Open*; or `xattr -dr com.apple.quarantine /Applications/IndieSilicon\ Studio.app`.
  The `indie` command is inside the app (`Contents/MacOS/indie`); link it with
  `sudo ln -s "/Applications/IndieSilicon Studio.app/Contents/MacOS/indie" /usr/local/bin/indie`.

## The first-run wizard

It opens by itself until you finish it or press *Not now*; open it again from the command palette
(Ctrl+K, *Set up IndieSilicon*). Every step can be skipped. What it does and when it asks:

1. **Check this computer.** OS, which tools and backends `indie doctor` finds.
2. **Install the tools.** `indie setup`: the pinned OSS CAD Suite, hash-checked, resumable, cancellable.
3. **WSL2 (Windows only).** Explains that turning on WSL2 changes Windows features and needs **one
   restart of Windows**, and does nothing until you press *Turn on WSL2* (`wsl --install
   --no-distribution`; Windows may ask for administrator permission, and if it refuses the wizard shows
   the exact command to run in an administrator terminal). After the restart, open IndieSilicon again:
   the wizard remembers where it was, sees that WSL2 is on and continues.
4. **Choose a PDK** (optional). Fab PDKs only, installed into the engine.
5. **Create a project.** Opens New Project with the counter sample.

The engine (IndieSilicon's own Linux system with the chip-layout tools) has no step of its own: on
Windows the *Set up everything (recommended)* card, shown beside the steps until the engine is there,
downloads the pinned engine, imports it as a WSL2 distro and installs the PDKs you tick. Only the
chip flow (Implement, signoff, tape-out) needs it. Importing your own rootfs, pulling a Docker image
and rolling back are on the command line (`indie engine import|pull|rollback`). Projects are never
touched (ADR-008).

The wizard's state is `onboarding.json` in the app's config folder. It says nothing about a local AI
assistant except "set up later in the Assistant panel": that model is a separate, user-started download.

The same operations are on the command line: `indie doctor`, `indie setup`, `indie engine status|
wsl-enable|import|pull|rollback|uninstall-data`, `indie pdk`, `indie new`.

## Updates

- **App:** the Tauri updater. A release built with the signing key (below) contains `latest.json`;
  the app checks `releases/latest/download/latest.json`, verifies the signature against the public key
  compiled into the app, and installs. In the app: the wizard's last step, *Check for updates*. Builds
  without a key (development, unsigned local builds) report "no update channel". The updater replaces
  the Windows installer install and the AppImage. An rpm or deb is updated by installing the new package.
- **Tools:** `indie setup` installs the pinned version and keeps the previous one; `indie setup
  --rollback` switches back.
- **Engine:** a new engine is a new distro or image next to the old one; `indie engine rollback`
  switches back. Projects are never touched.

## Diagnostics for a bug report

`indie diagnostics` (or *Save diagnostics* in the wizard) writes one zip: versions, `indie doctor`
output, `wsl --status` and `wsl -l -v` (Windows), Docker version, disk space and RAM, the wizard and
settings files, and recent log files. **No project files unless you tick "Include my project's source
files"** (`--include-sources`). Your user name, the machine name, home folders, e-mail addresses and
API keys are replaced by `<user>`, `<host>`, `<HOME>`, `<email>`, `<token>`. Nothing is sent anywhere;
look through the zip before you attach it, because automatic redaction can miss things.

## Code signing

IndieSilicon does not code-sign its builds (decided 2026-12-09). Unsigned builds work; the first start
asks once:

- Windows: SmartScreen says "Windows protected your PC". Choose *More info*, then *Run anyway*.
- macOS: Gatekeeper blocks the app. Choose *Open anyway* in System Settings > Privacy & Security.
- Linux: no warning for rpm, deb or AppImage.

## Signing keys and updates (maintainers)

The updater uses its own key pair, separate from OS code signing. **The private key never goes in the
repository** (CLAUDE.md rule 7).

1. Generate it once, on your own machine, outside the repo:
   `cd app && npx tauri signer generate -w ~/indiesilicon-updater.key` (it asks for a password).
2. Store the content of that file in the repository secret `TAURI_SIGNING_PRIVATE_KEY` and the password
   in `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Keep an offline backup (a password manager). **If the key is
   lost, installed apps can never update again**: users must install a new build by hand.
3. Put the content of the `.pub` file in the repository variable `TAURI_UPDATER_PUBKEY` (a public key,
   not a secret). `app/scripts/make-release-config.mjs` writes it, with the update endpoint
   `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`, into
   `app/src-tauri/tauri.release.conf.json` for the build. The committed `tauri.conf.json` has neither,
   so the updater plugin is only registered in release builds (`onboarding::updater_configured`).
4. A tag build then signs every bundle (`.sig` files) and the publish job writes `latest.json`.

To rotate the key: generate a new pair, ship one release signed with the old key that carries the new
public key, then switch the secret.

## Releasing (maintainers)

`.github/workflows/release.yml` builds Windows (NSIS), Linux (rpm, deb, AppImage), macOS (dmg), the CLI
archives for the three platforms, and `SHA256SUMS`.

- **Dry run:** *Actions, Release, Run workflow* on a branch (in a fork if you like). It builds
  everything and uploads the files as workflow artifacts; it creates no release and needs no tag.
- **Release:** bump the version in `Cargo.toml` and `app/src-tauri/tauri.conf.json` (the workflow checks
  that they equal the tag), then push the tag `vX.Y.Z`. The workflow creates a **draft** release; a person
  reads it, checks the files and publishes.
- **Windows website release:** publish the tested Windows x64 installer and its
  `SHA256SUMS` under the tag `app-X.Y.Z`. Set the website version in
  `website/src/site.config.ts`, run `npm run sync:release` from `website/`, and
  commit the generated metadata. The website uses this tag for its download card.
- **Local Windows build** (what the workflow runs, without the updater):

  ```powershell
  cd app
  npm ci
  node scripts/prepare-sidecar.mjs                   # builds indie and copies it to src-tauri/binaries
  npx tauri build --bundles nsis --config src-tauri/tauri.bundle.conf.json
  node scripts/collect-artifacts.mjs --label windows-x64 --out ..\dist-release
  ```

  Set `CARGO_TARGET_DIR` to keep the build off your system drive. The Tauri bundler downloads NSIS into
  its cache under `%LOCALAPPDATA%\tauri` the first time.
- **Fedora build prerequisites** (to build the rpm yourself on Fedora, not to run it):
  `sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget file libappindicator-gtk3-devel librsvg2-devel libxdo-devel rpm-build`.

## Run the app from source (developers)

```powershell
cd app
npm ci                  # once, and after package-lock.json changes
npx tauri dev           # starts Vite on :1420, builds indie-app (the first build takes a few minutes) and opens the window
```

Needs Node 22 or newer, the Rust toolchain from `rust-toolchain.toml` and the WebView2 runtime. Set `CARGO_TARGET_DIR` to keep
the build off your system drive. A source run shares the installed app's settings and recent list
(`%APPDATA%\dev.indiesilicon.studio`), so close the installed app first. Front-end edits reload the window, which
forgets the open project; Rust edits rebuild and restart the app. `cd app && npm test` runs the front-end tests.

## Fedora and Windows runtime packages at a glance

| | Needs | Installed by |
|---|---|---|
| Windows | WebView2 runtime | the installer, if missing |
| Fedora | `webkit2gtk4.1`, `gtk3` | `dnf`, as dependencies of the rpm |
| Debian/Ubuntu | `libwebkit2gtk-4.1-0`, `libgtk-3-0` | `apt`, as dependencies of the deb |
