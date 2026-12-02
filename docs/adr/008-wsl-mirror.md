# ADR-008: Physical-flow runs mirror the project into the Linux backend

Status: accepted, implemented by 6G-wsl-mirror (2026-12-01)

## Context
ROADMAP section 4 decided: physical-flow runs execute on the Linux backend's own filesystem and
sync results back, because OpenROAD and the PDK tools are slow on `/mnt/<drive>` (WSL2 serves
those through 9p) and developers keep their repository wherever they want. ADR-013 gave the
`LinuxWorkdir` trait; `PassThrough` covers Docker (bind mount) and Linux hosts. This ADR is the
WSL implementation (`indie_flow::wsl_mirror::WslMirror`).

## Why: measurement
Synthetic I/O job (20,000 files of 4 KB created, read back, deleted; one Python process inside
the distro, 2026-12-01, Windows 11, WSL2 Ubuntu, repo on F:, page cache warm):

| Where | create | read | delete | total |
|---|---|---|---|---|
| `/mnt/f/...` (host project on F:) | 104.7 s | 87.5 s | 66.3 s | 258.6 s |
| distro ext4 (`~/.indie/bench-*`) | 1.56 s | 0.22 s | 0.28 s | 2.05 s |

ext4 is about 126 times faster in total (67x create, 400x read, 237x delete). A flow touches
many small files, so a run on `/mnt` is dominated by the file system. Reproduce with
`cargo test -p indie-flow bench_mnt -- --ignored --nocapture` (80 MB, deleted afterwards).

## Decisions
1. **Layout.** `~/.indie/work/<hash>/` in the distro, `<hash>` = 16 hex digits of FNV-1a over the
   normalised host project path (lower case, `/`, no `\\?\`). Stable across Rust versions; one
   mirror per project.
2. **`prepare` copies sources, incrementally.** `wsl.exe -d <distro> -e rsync -rlt --delete
   --exclude=... -- /mnt/<drive>/<project>/ <mirror>/`. Excluded: `/runs`, `.git`, `target`,
   `node_modules`, `.scratch`, `*.vcd`, `*.fst`. `--delete-excluded` is not used, so what a flow
   pushed into the mirror's `runs/` survives the next `prepare`. No `--max-size`: skipping a big
   macro GDS silently would be worse than copying it. The mirror folder's mtime is touched on
   every prepare and means "last used".
3. **No `rsync` in the distro: `tar` fallback.** Two `tar` runs through one archive kept inside the
   mirror folder (`.indie-xfer.tar`, removed afterwards): `tar -c -C <project> --exclude... .`,
   then `tar -x -C <mirror>`. This replaces the "tar stream piped into `tar -x`" of the plan:
   `run_command` gives children a null stdin, and a hand-made pipe would need its own tree-kill.
   The fallback is not incremental (the mirror is emptied first so deleted sources vanish).
   This distro has rsync 3.2.7, so the fallback exists for other distros and is tested for real.
4. **`push(handle, paths, cancel)`** (new `LinuxWorkdir` method, default: check the paths).
   Flows write generated inputs (LibreLane `config.json`, `request.json`, the shim; ORFS
   `config.mk`, `constraint.sdc`, steps taken over from an earlier run) into the host run
   directory *after* `prepare`. They call `push` for the run directory, and LibreLane also for
   the run it resumes from. `rsync -R` with the `/./` anchor creates parents; no excludes, no
   `--delete`.
5. **`sync_back(paths)`** is the same copy in the other direction, no `--delete`, missing source
   paths are skipped (`--ignore-missing-args` / `tar --ignore-failed-read`), so a run that died
   early still syncs what exists. It runs with its own fresh cancel token: it is called after a
   cancelled run and must still bring the logs back. `sync_back_with(.., &CancelToken)` is there
   for callers that want to cancel it. Both reject an empty path (the whole project root: the
   flows build the path with `unwrap_or_default`), `..` and absolute paths.
6. **Everything is an argument vector** (`wsl.exe -d D --cd / -e prog args`, ADR-002), run with
   `run_command`: cancel and timeout kill the whole process tree (CLAUDE.md rules 2 and 6).
   `~` is not expanded by `-e`, so `HOME` is read once with `printenv HOME` and validated.
7. **Deletion safety.** `guard_mirror` accepts only `<home>/.indie/work/<16 lowercase hex>`.
   `cleanup(handle)`, the destination of every copy, the tar fallback's wipe and every entry
   `prune_stale_mirrors` finds pass it first; the handle's `kind` must be `wsl-mirror`.
8. **Pruning.** `WslMirror::prune_stale_mirrors(max_age)` lists direct children of
   `~/.indie/work` older than `max_age` (`find -mmin`), filters them through the guard and
   removes them. Follow-up: 6E's `indie runs prune` should call it, and the CLI should choose
   `WslMirror` instead of `PassThrough::at` on WSL when the flow needs PDK-heavy tools.

## Consequences
- Results exist on the host after every run, also failed and cancelled ones; the mirror is a
  cache that can be deleted at any time.
- Disk use on the distro (C:) is sources plus what a flow writes during a run; `cleanup` after a
  run, or `prune`, frees it.
- On Docker and Linux hosts nothing changes (`PassThrough`).

## Amendment: implemented in W9 (2026-12-02)
`indie flow` now selects the mirror (`indie_core::flowrun::prepare_flow`, the one setup the CLI,
the agent tools and autopilot share). `indie_flow::workdir::choose_workdir(backend kind, mode,
project path as the backend sees it)` decides; only the WSL backend ever mirrors:
- `[backends.wsl] mirror = "auto"` (default): mirror when the project is on a Windows drive
  (`/mnt/<letter>/...`); a project already on the distro's disk (`\\wsl.localhost\<distro>\...`) runs in
  place. `"always"` mirrors anyway, `"never"` keeps `PassThrough` (slow on `/mnt`).
- Docker and native Linux are unchanged (`PassThrough`); the setting has no effect there.
- The distro is the one that runs the tool (`wsl:<distro>` label of the resolved backend).
- `indie flow --dry-run` and `indie doctor` print the backend, the strategy and the reason
  (`doctor --json`: `flow_workdir`). `--check-ram` does not fill the mirror.
- The mirror is kept after a run (a cache, incremental on the next run), also after a failed or
  cancelled one; `indie runs prune --wsl-mirrors` removes old ones. Decision 8's follow-up on
  `prune` was done in W5; the run folders inside a mirror are not deleted after `sync_back`.

