# ADR-024: ihp-sg13cmos5l in the PDK catalogue

Status: accepted (2026-12-13). Done before 0.2 as an unblocker for a Tiny Tapeout design (REFLEX) that targets cmos5l.

## Context
Tiny Tapeout's IHP template (`ttihp-verilog-template`, `tt-gds-action@ttihp27a`) now builds on
**ihp-sg13cmos5l** by default. The catalogue had only ihp-sg13g2, so `indie pdk`, synthesis, STA and
GLS could not target the PDK that TT IHP designs are hardened on. all_free_pdks (the catalogue's pin
source) has no cmos5l entry. cmos5l only exists on IHP-Open-PDK's dev branch.

Both PDKs live in ciel's **ihp-sg13** family. ciel enables one version per family, so the two entries
cannot both be "enabled" at once, and the old `remove` (which deleted `ciel/<family>`) would delete the
other PDK's files too.

## Decision
- Add `ihp-sg13cmos5l` (class Fab, flow LibreLane, installer ciel, family ihp-sg13, variant
  ihp-sg13cmos5l). Pin = the open_pdks hash that **LibreLane 3.1.0rc1** resolves for it
  (`librelane.common.get_ciel_pdk_hash`), because that is what `tt-gds-action@ttihp27a` installs.
  Path patterns come from the files of that installed version.
- When two catalogue PDKs share a ciel family, `remove` and disk usage cover only
  `ciel/<family>/versions/<pin>` and the PDK's own variant link. Families with one PDK keep the old
  behaviour.
- Installing one of the two enables its version; the other then reports "enabled version: no" in
  `indie pdk verify`, and `indie pdk install <other>` re-enables it without downloading again.

## Consequences
- The pin moves with TT's LibreLane, not with all_free_pdks; the catalogue test records the source.
- TT export (`indie tapeout tinytapeout`, the app tab) still supports ihp-sg13g2 only; cmos5l there is
  backlog (it needs TT's cmos5l DEF templates and precheck checks).
