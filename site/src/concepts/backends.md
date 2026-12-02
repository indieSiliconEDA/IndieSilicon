# Backends

A **backend** is a place where a tool runs. IndieSilicon has three:

| Backend | What it is | Good for |
|---|---|---|
| `native` | A program on your own machine (your `PATH`, `INDIE_TOOL_PATH`, or an OSS CAD Suite from `indie setup`) | Simulation, lint, synthesis, formal |
| `wsl` | A program inside a WSL2 Linux distro (Windows only) | Verilator, or anything installed in your distro |
| `docker` | A program inside a container from an image you name | Place and route, signoff, and a known-good toolchain on any OS |

OpenROAD, Magic, Netgen and LibreLane only run on Linux. On Windows that means WSL or Docker.

## How `indie` chooses

For each tool the default is `auto`: native first, then WSL, then Docker. You can pin a tool in
`indie.toml`:

```toml
[backends]
verilator = "wsl"
yosys = "docker"

[backends.docker]
image = "indie-engine:local"
```

`indie doctor` prints which backend each tool resolved to. A run also records the backend it
used (`backend` in `run.json`).

## Docker details

- The project folder is mounted at `/work`. Extra folders (a PDK, say) are listed in
  `[backends.docker] mounts`. Nothing else of your machine is visible inside the container, and
  no host environment variables are passed on.
- There is **no default image**. Name one with `INDIE_DOCKER_IMAGE` or `[backends.docker] image`.
  `indie` never pulls an image by itself.
- The image must not have an `ENTRYPOINT` that swallows arguments: the tool name is the
  container command.
- Each tool call starts a container, which costs about a second.
- Cancelling a run stops the container, not only the `docker` client.

## Windows and WSL

`indie` runs WSL tools as `wsl.exe -d <distro> --cd <dir> -e <tool> <args...>`. It never builds
a shell command line, so quoting problems cannot happen. Windows paths are translated to
`/mnt/<drive>/...` and back, so diagnostics point at your Windows files.

Reading and writing a Windows drive from WSL is slow: one measurement of 20,000 small files was
about 126 times slower than the distro's own disk. So `indie flow` on the WSL backend works on a
**mirror**: it copies the project into the distro (`~/.indie/work/<hash>/`, `rsync` or `tar`,
incremental), runs the flow there, and copies the run folder back to `runs/flow/<id>` on your
drive. The run record, logs and paths you see are the same as without a mirror. A failed or
cancelled run still copies back what it produced, and the mirror stays as a cache for the next
run. `indie runs prune --wsl-mirrors` removes mirrors that were not used for 14 days.

```toml
[backends.wsl]
mirror = "auto"    # "auto" (default) | "always" | "never"
```

- `auto`: mirror when the project is on a Windows drive (`/mnt/c`, `/mnt/f`, ...); run in place
  when it already lives on the distro's disk.
- `always`: mirror in every case. `never`: run on the drive as it is (slow, but nothing is copied).
- Docker and native Linux never mirror; the setting is ignored there.

`indie flow --dry-run` and `indie doctor` print which backend and strategy a flow would use, and
why.

## Cancelling

Ctrl+C in the CLI cancels the run and kills the whole process tree of the tool: children,
grandchildren, the container.
