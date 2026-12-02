# ADR-014: Where PDKs live in each backend, and how `PDK_ROOT` reaches tools

Status: accepted (2026-11-27)

## Context
ADR-010: PDKs are downloaded on demand into the Linux backend and never bundled (all eight are
about 13 GB). ADR-008: heavy work happens on the Linux side's own ext4, because ciel and
all_free_pdks need real symlinks and case-sensitive paths and `/mnt/<drive>` is about ten times
slower. ADR-012: the engine image has an empty `/pdks` mount point and `ENV PDK_ROOT=/pdks`, and
the Docker backend (9A) can only bind-mount host directories, one `-v host:container` per mount.

Facts about the installers, checked against all_free_pdks commit
`23fda32cd909100b6684f6d2c246873ea10bfa06` and ciel `main` (3.3.0) on 2026-11-27:

- `ciel enable --pdk-root <root> --pdk-family <family> [-l <library>]... <version>` downloads a
  pre-built open_pdks tarball, unpacks it under `<root>/ciel/<family>/versions/<hash>/` and
  links `<root>/<variant>` (`sky130A`, `gf180mcuD`, `ihp-sg13g2`) to it. `-l` takes library
  names; `default` is resolved by ciel from its own table.
- icsprout55 and the ORFS platforms (asap7, nangate45, gt2n, osu025) are not in ciel. all_free_pdks
  installs them with sparse git checkouts, release archives whose SHA-256 it checks, patches,
  regex-derived files and an overlay, in `install_pdks.py`. That script hardcodes
  `PDK_ROOT = <repo>/pdks` and creates relative symlinks computed from that layout.

## Decision

### 1. Layout
```
<store>/all_free_pdks/            git checkout of all_free_pdks at its pinned commit
<store>/all_free_pdks/pdks/       = PDK_ROOT
    ciel/<family>/versions/<hash>/   managed by ciel
    sky130A, sky130B, gf180mcuD ...  ciel symlinks
    icsprout55/ orfs/ gt2n/ osu025/ asap7 -> orfs/... nangate45 -> orfs/...
    .cache/ .src/
```
`PDK_ROOT` is always `<store>/all_free_pdks/pdks`, for every PDK, ciel-managed or not. We run
`install_pdks.py` from its pinned checkout instead of porting its patch/derive/overlay logic to
Rust (CLAUDE.md rule 1). Because the script computes symlinks from `<repo>/pdks`, the checkout
must be the parent of `PDK_ROOT`; a symlinked `pdks` directory would break its relative links.

### 2. The store, per backend
| Backend | `<store>` | Notes |
|---|---|---|
| WSL | `$HOME/.local/share/indie/pdk` inside the distro (ext4) | `$HOME` is read once with `printenv HOME`. |
| Linux host | the same path | Native backend, only on Linux. |
| Docker | `/pdks` in the container | A host directory (`<indie tools dir>/pdks`, or `INDIE_PDK_DIR`, or a `[backends.docker] mounts` entry whose container path is `/pdks`) mounted read-write. |

`INDIE_PDK_STORE` (an absolute Linux path as the backend sees it) overrides the store.

The prompt for this task wrote `/pdk`; ADR-012 already created `/pdks`, so `/pdks` it is.

Docker Desktop on Windows and macOS: a bind mount of a Windows or macOS folder has no real
symlinks. `indie pdk install` reads `/proc/self/mountinfo` and refuses a store on `9p`, `drvfs`,
`virtiofs`, `fuseblk`, `fuse.grpcfuse`, `cifs`, `ntfs`, `vfat` and similar file systems, and
refuses a container store that is not a mount at all (everything would vanish with `--rm`).
A named Docker volume is the right answer there, but `indie-exec`'s `Mount` only accepts host
directories. That is a follow-up for 9A (accept `name:/pdks` volumes). On Windows, WSL is the
supported path until then.

### 3. How `PDK_ROOT` reaches tools
Never by inheritance. `wsl.exe -e` and `docker run` do not forward the host environment, and the
image's `PDK_ROOT=/pdks` does not match this layout. Wave 3 tasks get it explicitly:

- `PdkManager::paths(name, std_cell_lib)` returns `PdkPaths` with absolute Linux paths for
  Liberty (per corner), LEF, tech LEF, GDS and Verilog, and `PdkPaths::env()` /
  `PdkManager::env()` return `PDK_ROOT`.
- `indie_pdk::env_prefix(env, program, args)` turns that into `env PDK_ROOT=<root> <program>
  <args...>`, an argument vector that works in every backend without a shell (rule 2).
- Tools that take a flag (`librelane --pdk-root`) should use the flag.

### 4. Installers
- ciel PDKs: `env -u PDK -u PDK_FAMILY -u PDK_ROOT ciel enable --pdk-root <root>
  --pdk-family <family> -l <lib>... <version>`. The `env -u` removes variables ciel would read
  (same as all_free_pdks). Library names are spelled out per PDK in the catalogue rather than
  `default`, so a ciel upgrade cannot change what is installed. Up to three attempts; ciel cleans
  up after a failed download.
- `--lean` installs ciel's default library set. For sky130 that omits `sky130_fd_sc_hs`, which
  all_free_pdks adds on top (5.6 GB for both variants upstream). For gf180mcu and ihp-sg13g2
  the all_free_pdks pin already is ciel's default set, so `--lean` changes nothing and says so.
- Other PDKs: `git init`/`remote add`/`fetch --depth 1 origin <commit>`/`checkout --detach` of
  all_free_pdks into `<store>/all_free_pdks`, then `python3 install_pdks.py --only <name>
  --skip-space-check` (we check space ourselves).
- Resume: every step is idempotent. `install` first runs `verify`; if it passes, nothing runs.
  Otherwise the installers pick up where they stopped (ciel re-downloads its tarball;
  install_pdks.py skips completed checkouts, assets and links).
- Cancel: Ctrl+C cancels the run; `indie-exec` kills the process tree, and the Docker backend
  removes the container.

### 5. Pins
`crates/indie-pdk/src/pdks.toml` is the single catalogue: versions, commits, release hashes,
size, flow, class, licence and file patterns. The ciel hashes and git commits are copied from
all_free_pdks `pdks.json`. all_free_pdks pins ciel 2.3.1 in a private venv; the engine image
ships ciel 3.3.0 (`engine/versions.lock`). The `-l` flag exists in both, and the PDK versions
are open_pdks hashes independent of the ciel version, so we use the backend's ciel and record
the difference here.

### 6. Verify
`verify` checks, for ciel PDKs: the pinned version directory exists, the variant link points
into it, and the expected library directories exist. For git PDKs: `git rev-parse HEAD` of each
checkout equals the pinned commit, each release archive's SHA-256 marker matches (all_free_pdks
deletes the archive after extracting and keeps its hash), and the files the platform needs
exist. All PDKs: the standard cell files can be discovered (below).

### 7. Path discovery
No path is built by string concatenation in code. The catalogue holds regular expressions per
file kind; the manager lists the installed directory with `find -H ... -printf '%P\n'` (pruning
`libs.tech` and `.git`) and matches them. A miss is an error naming the patterns and nearby
files. The ciel-PDK and ORFS patterns follow the LibreLane/open_pdks `config.tcl` and ORFS
`config.mk` of the pinned versions; icsprout55 follows the overlay's `config.tcl`.

### 8. Fab and Learning
`PdkClass::is_manufacturable()` is the only place that decides whether tapeout or
"manufacturing-ready" UI may appear. `Fab` and `FabExperimental` are true; `Learning` (asap7,
nangate45, gt2n, osu025) is false and carries the banner "Predictive PDK, not manufacturable".
The catalogue loader rejects a Learning PDK on LibreLane and a Fab PDK on ORFS.

## Consequences
- One extra small git checkout (all_free_pdks, a few MB) for the non-ciel PDKs; ciel-only
  installs need no checkout.
- `indie pdk` works on Windows through WSL only, until 9A supports named volumes.
- Two concurrent `indie pdk install` runs are not guarded by a lock (follow-up).
- Bumping a PDK means editing `pdks.toml` from a newer all_free_pdks and running the real
  install test.

## Alternatives rejected
- Port `install_pdks.py` to Rust: duplicates patch, derive and overlay logic that upstream tests
  (rule 1) and drifts from the pinned pins.
- A PDK store on the Windows side (`/mnt/c/...`): no symlinks, slow, refused by upstream.
- Baking PDKs into the engine image: ADR-010.
- Relying on the image's `PDK_ROOT=/pdks`: does not hold with the all_free_pdks layout and is
  wrong outside Docker.
