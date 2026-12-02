#!/usr/bin/env bash
# Tool-chain smoke test. Runs inside the engine image and needs no `indie` binary and no PDK:
# simulate a tiny counter (iverilog, Verilator), synthesize it with Yosys (also through the
# yosys-slang frontend), prove a property with SBY, check that the physical-design tools start,
# and run KLayout headless (thumbnail and bridge macros). Exits non-zero on the first failure.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
cp "$here"/counter.v "$here"/counter_tb.v "$here"/counter.sby .

step() { printf '\n== smoke: %s\n' "$*"; }
expect_pass() { grep -q '^PASS$' "$1" || { echo "smoke: testbench did not print PASS" >&2; cat "$1" >&2; exit 1; }; }

step "iverilog simulation"
iverilog -g2012 -o sim_iv counter.v counter_tb.v
vvp sim_iv | tee iv.log
expect_pass iv.log

step "verilator simulation"
verilator --binary --timing -Wno-fatal --Mdir obj_vl --top-module counter_tb counter.v counter_tb.v > vl_build.log 2>&1 \
  || { cat vl_build.log >&2; exit 1; }
./obj_vl/Vcounter_tb | tee vl.log
expect_pass vl.log

step "yosys synthesis (generic)"
yosys -q -p "read_verilog counter.v; synth -top counter -flatten; stat; write_verilog -noattr synth.v" | tee ys.log
test -s synth.v

step "yosys synthesis (yosys-slang frontend)"
yosys -q -p "read_slang counter.v --top counter; synth -top counter; stat" | tee ys_slang.log

step "sby bounded proof (z3 and yices)"
sby -f counter.sby
sed 's/smtbmc z3/smtbmc yices/' counter.sby > counter_yices.sby
sby -f counter_yices.sby

step "eqy and extra solvers start"
eqy --help > /dev/null
boolector --version
bitwuzla --version
slang-server --help > /dev/null 2>&1 || slang-server --version

step "physical-design tools start"
openroad -version
openroad-librelane -version
klayout -v
magic --version 2> /dev/null || magic -dnull -noconsole --version 2> /dev/null || true
netgen -batch quit
ngspice -v | head -n 3

step "klayout headless (no display): GDS, thumbnail, bridge"
klay="$here/../klayout"
klayout -zz -nc -rx -r "$here/make_gds.py" -rd out="$work/t.gds"
klayout -zz -nc -rx -r "$klay/render_thumbnail.py" -rd gds="$work/t.gds" -rd out="$work/t.png" -rd w=128 -rd h=128 | tee kl.log
grep -q '^indie-thumbnail: ok TOP' kl.log
test -s "$work/t.png"
python3 -I "$here/bridge_check.py" "$klay" "$work"

printf '\n== smoke: OK\n'
