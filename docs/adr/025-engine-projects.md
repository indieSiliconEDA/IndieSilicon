# ADR-025: Projects that live inside the engine

Status: accepted (2026-12-14). Done for a Tiny Tapeout design (REFLEX) whose repository lives in the engine's own disk.

## Context
Some people keep the project in the WSL engine (`\\wsl.localhost\<distro>\home\me\chip`), not on a Windows
drive: the tools and the PDKs are there, and the distro's disk is about 126 times faster for small files (ADR-008).
ADR-008 already runs a flow on such a project in place (no mirror). Two things still went wrong:

- With a plain `Ubuntu` installed next to the engine, the WSL backend picked `Ubuntu` (the first distro that
  `wsl -l -q` lists), so tools ran in a distro that cannot see the project.
- `auto` tried the Windows tools first. Windows Verilator cannot read a `\\?\UNC\wsl.localhost\...` path, so a project
  needed a `[backends]` table that sent every tool to WSL.

The desktop app could only open a project through the native folder picker, and its front end turned
`\\?\UNC\host\share\...` into the relative path `UNC/host/share/...`, so no file of such a project opened.

## Decision
1. **The distro is chosen by where the files are.** `WslBackend::detect_for(project)`: the distro in the project path, else
   `INDIE_WSL_DISTRO`, else the current engine of `engine.json` (only while it is still installed), else the first usable
   distro. The first rule is not optional: no other distro can see those files. `pick_distro` is a pure function with tests.
2. **`auto` resolves in that distro only** for a project on a distro's disk (`Toolchain::detect_in`, `engine_only`). An
   explicit `[backends]` entry still wins. A tool the distro lacks is "not found" (a clear message), not run on Windows
   against a path it cannot read. Projects on Windows drives and on Linux and macOS keep the old order.
3. **Both spellings of a location work.** `/home/me/chip` (Windows only: `normalize_project_input`) and the UNC path open
   the same project, in `indie -C`, in the app's `open_project` and in the Open Engine Project dialog.
4. **The app shows where the files live.** `ProjectInfo.engine` and `RecentProject.engine` carry `{ distro, path }`.
   "Engine files" starts the native picker in the engine user's home (`printenv HOME` in the distro, an argument vector).
5. **The terminal is a shell in the engine**, started with `--cd <linux path>`, for a project in the engine; a terminal that
   started before any project opened (and was not typed into) is replaced when the project opens.
6. **Front-end path helpers know `\\?\UNC\`**: `normalizePath` and the language server's `pathToUri` map it to `//host/share`
   (`file://host/share`), not to a relative path and not to host `?`.

## Consequences
- No mirror copy and no Windows-side copy of the project. A change made in the engine by another program may not be
  announced to the app (not verified: Windows does not reliably report changes on `\\wsl.localhost`); Refresh file tree reads it again.
- The files are read through the 9p share, which is slower than a Windows drive for big trees. Tools run on the distro's
  own disk, at full speed.
- Not done: installing a PDK into the engine from the app for a project there (the PDK pages already target the engine),
  and a file watcher for engine files.
