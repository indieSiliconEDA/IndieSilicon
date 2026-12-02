#!/bin/sh
# Build-time helper (run as root by the Dockerfile). Creates one tiny launcher per engine tool
# in /usr/local/bin so tools resolve from a bare PATH and carry their environment with them.
# Fails the build if a required tool cannot be found.
set -eu

TOOLS="${TOOLS:-/foss/tools}"
libexec=/opt/indie/libexec
mkdir -p "$libexec"

# name -> real executable. First existing candidate wins.
find_real() {
  for c in "$TOOLS/bin/$1" "$TOOLS/yosys/bin/$1" \
    "$TOOLS/klayout/$1" "$TOOLS/slang/bin/$1" "$TOOLS/verible/bin/$1" "$TOOLS/magic/bin/$1" \
    "$TOOLS/netgen/bin/$1" "$TOOLS/ngspice/bin/$1" "$TOOLS/iverilog/bin/$1" \
    "$TOOLS/verilator/bin/$1" "/opt/indie/solvers/bin/$1" "/usr/local/bin/$1"; do
    if [ -x "$c" ] && [ ! -d "$c" ]; then
      printf '%s\n' "$c"
      return 0
    fi
  done
  return 1
}

make_wrapper() { # name real
  cat > "/usr/local/bin/$1" << WRAP
#!/bin/sh
. /opt/indie/env.sh
exec "$2" "\$@"
WRAP
  chmod 755 "/usr/local/bin/$1"
}

required="yosys yosys-config yosys-smtbmc yosys-abc sby eqy iverilog vvp verilator
  verible-verilog-lint verible-verilog-format verible-verilog-syntax slang-server
  openroad sta klayout magic netgen ngspice ciel cocotb-config
  yices-smt2 z3 bitwuzla boolector verilator_coverage slang vcd2fst fst2vcd"
for name in $required; do
  real="$(find_real "$name")" || { echo "install-wrappers: required tool '$name' not found" >&2; exit 1; }
  # Never wrap a wrapper of ours, and keep a pip console script's real file out of the way.
  case "$real" in /usr/local/bin/*) mv "$real" "$libexec/$name"; real="$libexec/$name" ;; esac
  make_wrapper "$name" "$real"
done

# LibreLane: keep the pip console script, drop IIC's --manual-pdk wrapper default so that the
# flow shim (6A) decides how PDKs are located.
if [ -x /usr/local/bin/librelane ] && ! grep -q INDIE_ENGINE_ENV /usr/local/bin/librelane 2> /dev/null; then
  mv /usr/local/bin/librelane "$libexec/librelane"
fi

# Two OpenROAD builds ship (as in IIC-OSIC-TOOLS): `openroad` and `sta` are the Bazel build that
# ORFS uses, `openroad-librelane` is the CMake build the pinned LibreLane is tested against
# (only it supports `openroad -python`). LibreLane gets it first on PATH, as IIC's own wrapper does.
lln_bin="$TOOLS/openroad-librelane/bin"
[ -x "$lln_bin/openroad" ] || { echo "install-wrappers: $lln_bin/openroad not found" >&2; exit 1; }
make_wrapper openroad-librelane "$lln_bin/openroad"
cat > /usr/local/bin/librelane << WRAP
#!/bin/sh
. /opt/indie/env.sh
PATH="$lln_bin:\$PATH"
export PATH
exec "$libexec/librelane" "\$@"
WRAP
chmod 755 /usr/local/bin/librelane
