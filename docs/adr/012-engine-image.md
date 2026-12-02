# ADR-012: The engine image is derived from a pinned IIC-OSIC-TOOLS release

Status: accepted (2026-11-27)

## Context
Phases 5 to 8 need Linux-only tools (OpenROAD, Magic, Netgen, LibreLane, KLayout with its
Python module) plus the front-end tools (Yosys with yosys-slang, Verilator, Icarus, SBY, EQY,
solvers, verible, slang-server, cocotb). One pinned image serves two backends (ADR-002): the
Docker backend runs it directly, and the same filesystem is exported as a WSL rootfs.
ADR-010 forbids bundling PDKs. CLAUDE.md rule 8 requires pinned versions.

Two ways to get there:

1. Build from `ubuntu:24.04` and compile every tool from a pinned commit.
2. Derive from IIC-OSIC-TOOLS (JKU), pinned by tag and digest, and add only what is missing.

## What IIC-OSIC-TOOLS gives us (checked against tag 2026.11, 2026-11-23)
- Licence: Apache-2.0 for the build scripts. The tools inside keep their own licences
  (GPL, LGPL, MIT, BSD, Apache). That is the same position we would be in with option 1.
- Contents: yosys 0.71 with sby, eqy, mcy and yices2, the yosys-slang and GHDL plugins,
  iverilog, Verilator 5.054, verible, slang, OpenROAD (a CMake build pinned to the revision its
  LibreLane is tested against, plus the Bazel-built one), LibreLane 3.1.0.dev6, ciel, cocotb
  2.1.0, KLayout 0.30.14, Magic 8.3.706, Netgen 1.5.332, ngspice 47, and much more.
  `_build/tool_metadata.yml` pins the source commit of every tool.
- It also contains: PDKs (sky130, gf180mcu, ihp, ics55, asap7), a VNC/noVNC desktop, JupyterLab,
  xschem, openEMS, Palace, Xyce, a RISC-V toolchain and so on. The published image is about
  4.2 GB compressed (README: plan for 20 GB of disk).
- Missing for us: bitwuzla, boolector, z3 (only yices2 ships), slang-server.
- Cadence: a release roughly every month (2026.06, .07, .08, .09, .10, .11), each pinning all
  tools together. Ubuntu 24.04 base today; a move to 26.04 is planned upstream.
- Registry: Docker Hub `hpretl/iic-osic-tools`, multi-arch (amd64, arm64).

## Decision
Derive from `hpretl/iic-osic-tools` pinned to tag `2026.11` **and its digest**
(`sha256:bc8a36ad...`). `engine/Dockerfile`:

- adds bitwuzla, z3 and slang-server as release binaries verified by SHA-256, and builds boolector
  from its pinned commit (the only compile step, a few minutes);
- deletes what we do not ship: `/foss/pdks` (ADR-010; `/pdks` is an empty runtime mount point),
  the examples, and tool trees outside our scope (openEMS, Palace, Xyce, RISC-V toolchain,
  xschem and similar);
- copies the result into `FROM scratch` so deleted files do not stay in lower layers, and sets
  the environment explicitly;
- installs a small launcher per tool in `/usr/local/bin` that sources `/opt/indie/env.sh`. IIC
  sets PATH, PYTHONPATH and LD_LIBRARY_PATH in a login-shell profile script, which neither
  `docker run image tool` nor `wsl -e tool` runs. The launchers fix that without an ENTRYPOINT
  (9A needs the tool to be the container command);
- adds user `indie` (uid 1000) and `/etc/wsl.conf` (default user, `appendWindowsPath=false`).

`engine/versions.lock` records every tool, how it was installed and a check that runs in the
image (`check-versions.sh`). Bumping the base is one edit to the tag and digest, then a rebuild
and a green `check-versions.sh`.

## Why not build from Ubuntu 24.04
- Time and memory. OpenROAD, KLayout, Yosys with plugins, Verilator, Magic, Xyce-free subset:
  several hours of compilation on 12 cores, and OpenROAD's link step wants more than the 8 GB
  Docker Desktop gives on the dev machine. Every update repeats it. CI caching helps only partly.
- Maintenance. We would own about 25 build recipes, their dependency pins (Boost, SWIG, spdlog
  versions that Ubuntu 24.04 lacks) and the patches IIC carries (an OpenROAD pad-connection
  fix, a LibreLane gzip-Liberty fix). IIC already does this for a community of users and
  tests it with its own suite.
- Network. The dev machine measured 0.3 to 1 MB/s to the registries. Source builds download
  more than a 4 GB pull and cannot be resumed as easily.

## Costs we accept
- Size. The final image is a few GB larger than a hand-built one would be even after trimming,
  and a first pull takes long on slow links (measured numbers are in
  `docs/status/9B-engine-image.md`).
- Single upstream. If Docker Hub removes the tag we cannot rebuild. Mitigation: the digest is
  pinned, CI publishes our own flattened image to GHCR, and `tool_metadata.yml` lists every
  source commit if a source build ever becomes necessary (option 1 stays possible, we do not
  throw the information away).
- Upstream choices come with the base: LibreLane is `3.1.0.dev6` (a 3.x pre-release, matched by
  upstream to its OpenROAD revision), not the 3.0.x stable line. Moving to stable means
  validating a full flow against a PDK, which needs the PDK install of task 5A. Until then the
  tested pair stays together.
- amd64 only. The Dockerfile pins the amd64 release assets for the extra tools. arm64 is a
  follow-up.

## Licence notes
Redistributing the flattened image means redistributing GPL/LGPL binaries. Source offers are
satisfied by the pinned upstream commits in `versions.lock` and the base image's
`tool_metadata.yml`; the image keeps `/foss/tools/*/SOURCES`. A NOTICE file for the published
image belongs to task 9E (installers).

## Consequences
- The Docker backend has no default image (removed after the repo audit: a default name would be pulled and run
  unverified). Once the image is published, set it in `indie.toml` or document `ghcr.io/indiesilicon/engine@sha256:<digest>`.
  Superseded line: `DEFAULT_IMAGE` becomes `ghcr.io/indiesilicon/engine:<date-version>`
  (never `latest`); the tag is bumped with every verified engine release.
- WSL users get the same filesystem through `engine/export-wsl.sh`.
- Updating tools means updating the base pin; per-tool overrides go in the Dockerfile and
  `versions.lock` together.

## Validation (2026-11-27, task 9B-engine-build)
The image was built and run on the dev machine (Docker Desktop 29.7, WSL2 backend, Windows 11).
Details and exact commands are in `docs/status/9B-engine-build.md`.
- Flat single-layer image, no ENTRYPOINT, runs as uid 1000 `indie`; `check-versions.sh` passes
  for all 24 pinned tools and `smoke/run.sh` passes, with every tool started as the bare
  container command (`docker run --rm indie-engine:local yosys -V`), no login shell.
- Size: about 12.1 GB on disk in Docker Desktop (a 9.2 GB flat layer, 2.9 GB compressed).
  `/usr` is 6.3 GB of it (IIC's apt layer, including its desktop stack); trimming that is a
  follow-up, not done here because every trim needs a full flatten and a tool re-test.
- Corrections found by the first real build: `PDK_ROOT` is not set in the image (ADR-014 hands it
  to tools explicitly; `/pdks` stays an empty, uid-1000 mount point); `openroad` is the Bazel
  build IIC puts on PATH (what ORFS uses) and `openroad-librelane` is the CMake build that only
  the `librelane` launcher puts first on PATH; `PYTHONPATH` lists `/usr/local/.../dist-packages`
  before Ubuntu's `/usr/lib/python3/dist-packages` (the reverse broke cocotb's embedded Python).
- The `COPY --from=slim / /` flatten works but is slow: about 63 min on a cold, contended first
  build; later builds that reuse the cached `slim` stage take 7 to 15 min. CI should cache it.
