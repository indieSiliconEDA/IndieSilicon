# Getting started

You need three things: the `indie` program, some EDA tools, and (for layouts only) a PDK. The
first-run wizard in the desktop app walks through all three.

## 1. Install IndieSilicon

Download the installer for your system from the releases page and check it against `SHA256SUMS`.
The builds are **not signed** yet, so Windows and macOS warn the first time.

| System | File | Install |
|---|---|---|
| Windows 10/11 | `IndieSilicon-<version>-windows-x64-setup.exe` | Run it. SmartScreen: *More info*, *Run anyway*. No administrator needed. Say yes to "add indie to PATH". |
| Fedora | `IndieSilicon-<version>-linux-x86_64.rpm` | `sudo dnf install ./IndieSilicon-<version>-linux-x86_64.rpm` |
| Debian, Ubuntu, any Linux, macOS | `.deb`, `.AppImage`, `.dmg` | See `docs/install.md` in the repository. |
| Command line only | `indie-cli-<version>-<platform>.zip` or `.tar.gz` | Unpack and put `indie` on your `PATH`. |

The installer contains the desktop app and the `indie` command. It contains no EDA tools and no
models: the first-run wizard in the app (or `indie setup`, below) downloads the tools you pick, and
turns on WSL2 on Windows when you ask it to (that needs one restart of Windows; the wizard carries on
afterwards). Uninstalling asks before it removes downloaded tools, the engine in WSL or Docker, and
never deletes your projects. `indie diagnostics` writes a zip for bug reports without any of your
project files unless you ask. The full guide, including Fedora details, signing and updates, is
`docs/install.md` in the repository.

To build from source instead, with Rust 1.88 or newer:

```sh
git clone <the repository URL>
cd IndieSilicon
cargo install --path crates/indie-cli
indie --version
```

`cargo install` puts `indie` in `~/.cargo/bin`. Make sure that folder is on your `PATH`.

## 2. Get the tools

`indie` looks for each tool in this order:

1. folders in the `INDIE_TOOL_PATH` environment variable
2. an installed OSS CAD Suite (`indie setup` installs one, see below)
3. your normal `PATH` and a few common install folders
4. on Windows, inside your WSL2 distro
5. a Docker image, if you name one (`INDIE_DOCKER_IMAGE`)

You need only enough tools for the stage you want to try:

| You want to | You need | Easiest way |
|---|---|---|
| Lint and simulate | Icarus Verilog or Verilator | `indie setup`, or install Icarus yourself |
| Synthesize, check equivalence, formal | Yosys, EQY, SymbiYosys | `indie setup`, or the engine image |
| Place and route, check the layout | OpenROAD, LibreLane, KLayout, Magic, Netgen and a PDK | Windows: the engine (Option D). Elsewhere: Docker with a Linux image |

### Option A: `indie setup` (Windows, Linux, macOS)

```sh
indie setup
```

This downloads one pinned release of the [OSS CAD Suite](https://github.com/YosysHQ/oss-cad-suite-build)
(2026-11-26), checks its SHA-256 hash, and unpacks it into your user folder. The download is
about 580 MiB and it takes about 2 GiB on disk. If it is interrupted, run it again and it
resumes. `indie setup --status` shows what is installed. `indie setup --remove` deletes it.

On Windows, `indie equiv` also needs `make`, `bash`, `grep` and `awk`. `indie doctor` tells you
which ones are missing.

Only the Windows build of this was tested end to end here. The Linux and macOS archives are
pinned by hash but were not run.

### Option B: Docker with the engine image

The engine image holds the whole toolchain (Yosys 0.71, Verilator 5.054, SymbiYosys, EQY,
OpenROAD, LibreLane, KLayout, Magic, Netgen and more). It is **not published yet**, so you build it
yourself from the `engine/` folder of the repository. Expect a large download and about 80
minutes the first time, and 12 GB of disk:

```sh
docker build -t indie-engine:local engine/
export INDIE_DOCKER_IMAGE=indie-engine:local
```

There is deliberately no default image name. Until you set `INDIE_DOCKER_IMAGE` (or
`[backends.docker] image` in `indie.toml`), `indie` does not use Docker. The engine image has
no PDKs inside.

### Option C: WSL2 (Windows)

If a WSL2 distro has the tools installed (for example Verilator), `indie` finds them
by itself. Use `INDIE_WSL_DISTRO` to pick a distro.

### Option D: the engine in WSL2 (Windows, one click)

In the desktop app, the setup wizard's **Set up everything** card downloads IndieSilicon's engine: a
pinned Linux system with the whole layout toolchain, published as a release in SHA-256-checked parts
(about 2.9 GB, about 10 GB installed). It imports it as its own WSL2 distro (`indie-engine-<version>`)
on the drive you choose, uses it for every Linux tool, and installs the PDKs you tick into it (the Fab ones are ticked at first; the Learning ones are listed too).
Your own WSL distros are never used or changed. On the command line: `indie engine status`,
`indie engine import`, `indie engine rollback`.

### Check what was found

```sh
indie doctor
```

```text
Backends
  native             yes
  wsl:Ubuntu         yes
  docker:            no

Tools
  iverilog                 native       Icarus Verilog version 14.0 (devel) ()
  verilator                wsl:Ubuntu   Verilator 5.020 2024-01-01 rev (Debian 5.020-1)
  yosys                    -            not found (Yosys synthesis)
  ...
```

A `not found` line means the tool is not installed or not on a backend IndieSilicon can reach; the
text in brackets says what it is for.

## 3. Make a project and run it

```sh
indie new my_counter
cd my_counter
indie sim
```

If that prints `PASS`, the basics work. Continue with the
[first simulation tutorial](tutorials/01-first-simulation.md).

## 4. PDKs (only for layouts)

A PDK (process design kit) describes a manufacturing process: cell libraries, layers, design
rules. Place and route cannot run without one. `indie pdk list` shows the PDKs IndieSilicon knows
and their class. On Windows, **Set up everything** installs the PDKs you tick into the engine, Learning ones included.
`indie pdk install sky130A --lean` does the same from the command line; it brings its own pinned
`ciel` and changes nothing else on the system. **A full PDK install has not been run end to end by
the authors** (several GB on a slow link), so treat it as unverified.

The tutorials use a Docker image that already contains PDKs under `/foss/pdks`:
[IIC-OSIC-TOOLS](https://github.com/iic-jku/IIC-OSIC-TOOLS). See
[tutorial 3](tutorials/03-first-gds.md) for the exact setup.

## Troubleshooting

- `indie doctor` lists a tool as `not found`: install it, or pick another backend. See
  [Backends](concepts/backends.md).
- A command exits with status 2: it could not run (a missing tool, bad `indie.toml`). Status 1
  means it ran and the design failed (a failing test, a lint error).
- Every command takes `--json` if you want machine-readable output.
