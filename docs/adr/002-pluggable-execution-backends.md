# ADR-002: Pluggable execution backends

Status: accepted (2026-11-26)

## Context
Front-end tools (Yosys, Icarus, Verilator, SBY) have native builds for Linux, macOS and
Windows. Back-end tools (OpenROAD, Magic, Netgen, LibreLane) are Linux only. Developers also
already have tools installed in different places (a native Icarus on Windows, Verilator inside
a WSL distro, a Docker image such as IIC-OSIC-TOOLS).

## Decision
`indie-exec` defines a `Backend` trait:
- `id()`, `is_available()`
- `which(tool)`: does this backend provide the tool?
- `to_backend_path(host_path)` / `to_host_path(backend_path)`: path translation
- `run(Invocation) -> Output`, with streaming lines, a timeout and cancellation

Implementations:
- **Native**: `std::process::Command` with PATH lookup plus extra search dirs (e.g. an
  OSS CAD Suite install).
- **WSL** (Windows only): `wsl.exe -d <distro> --cd <dir> -e <tool> <args...>`. Always `-e`
  (direct exec), never `-- bash -c`, which re-parses through a shell. Paths map
  `C:\x\y` ⇄ `/mnt/c/x/y`. wsl.exe's "Failed to translate" PATH warnings on stderr are
  filtered.
- **Docker** (Phase 6): `docker run` with the project bind-mounted.
- **SSH** (v1.x).

Tool resolution: `indie.toml [backends] <tool> = "auto" | "native" | "wsl" | "docker"`.
`auto` tries native, then WSL, then Docker.

## Consequences
- Diagnostics from tools in WSL contain Linux paths; adapters must map them back with
  `to_host_path` so the CLI/editor show host paths.
- Cancellation must kill the process tree on every backend (on Windows: `taskkill /T /F`; in
  WSL the kill of wsl.exe terminates the Linux process).
- The same trait serves remote/cloud execution later.
