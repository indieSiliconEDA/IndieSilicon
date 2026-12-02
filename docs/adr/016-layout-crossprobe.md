# ADR-016: layout cross-probing (task 8C)

Status: accepted (8C). Builds on the KLayout bridge of 8A (`crates/indie-layout`).

## Context
Clicking a DRC marker or a timing path in the signoff page must zoom and highlight in KLayout, and a
selection in KLayout must show up in the app. Three questions needed a decision.

## Decisions
1. **One session manager in core.** `indie_layout::Probe` owns the one KLayout of the project. It takes a
   launcher closure, so the app starts the real KLayout (`KLayout::launch`, process tree killed on drop) and tests
   connect to the fake bridge of `indie_layout::fake` (feature `test-util`). The Tauri layer
   (`app/src-tauri/src/layout.rs`) only resolves paths and forwards. A run change calls `open` on the live session
   (about 100 ms) instead of starting KLayout (4 to 6 s, 8A's numbers); another project, a dead connection or a
   closed window starts a new one.
2. **DRC markers go through `select_marker`, with a box fallback.** The signoff page gives `(rule, box)`. The
   index of the marker is found by matching the box against the run's `drc.klayout.lyrdb` (7A's parser, same file and
   order the page shows). KLayout's answer must have the clicked box; otherwise, and for Magic-only runs (no
   `.lyrdb`), the clicked box is highlighted and zoomed to. The result says which path was used.
3. **Cell boxes come from the run's ODB, read by an `openroad` batch script.** DEF has the origin and orientation of
   each cell but not its size (that is in the cell LEF, which is not in the run folder), and the GDS cell box
   includes well overhang, so neither is exact. `read_db` plus `getInsts`/`getBBox` is exact (checked on the golden spm
   run: `_128_` sits at the DEF `PLACED` point). It runs through the same backend resolution as every other tool
   (native, WSL or the engine image), is cached as `<run>/.indie/instances.json`, and has a CLI twin,
   `indie layout boxes`. The same table maps a KLayout selection (cell name and box, no instance name) back to the
   placed instance by box containment.
4. **Source of a selected cell is best effort.** Only the hierarchical Yosys JSON (`final/json_h`) keeps `src`, and the
   flow renames cells when it maps to the library, so most placed cells have none. The page says so.
5. **PDK `.lyp`.** `indie-pdk` lists literal `lyp` paths per PDK (sky130A, gf180mcuD, ihp-sg13g2); the app looks in the
   Docker PDK store on the host (`docker_store_dir`). A PDK inside WSL or a Linux home is not reachable by a Windows
   KLayout, so KLayout opens with default colours and the page says why.
6. **Thumbnails.** LibreLane's own `final/render/*.png` when present, else `KLayout::thumbnail` (`-zz`, no window)
   cached in the run folder. The PNG goes to the page as raw IPC bytes shown through a blob URL (CSP `img-src blob:`).

## Consequences
Rule 3 holds: every path has a core function and a CLI twin (`indie layout open --rdb --marker`, `indie layout boxes`).
Rule 6: sessions are killed with their process tree on drop, on `layout_close`, and when the window is destroyed;
`layout_cancel` aborts a start in progress. Learning PDKs never get a manufacturing claim: nothing here says anything about
readiness.
