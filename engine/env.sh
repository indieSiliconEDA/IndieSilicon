# Sourced by every wrapper in /usr/local/bin (see install-wrappers.sh). It reproduces what
# IIC-OSIC-TOOLS sets up in /etc/profile.d/iic-osic-tools-setup.sh, but statically and
# without starting Python, so it also works for non-login, non-interactive starts:
# `docker run <image> yosys ...` and `wsl -d <distro> -e yosys ...`.
# shellcheck shell=sh
if [ -z "${INDIE_ENGINE_ENV+x}" ]; then
  INDIE_ENGINE_ENV=1
  export INDIE_ENGINE_ENV
  export TOOLS="${TOOLS:-/foss/tools}"
  # PDKs are never baked into the image (ADR-010) and PDK_ROOT is deliberately NOT set here:
  # ADR-014 puts it at <store>/all_free_pdks/pdks and hands it to every tool explicitly
  # (`env PDK_ROOT=... tool`). /pdks is only the empty mount point for the store.
  export PATH="/opt/indie/solvers/bin:$TOOLS/bin:$TOOLS/yosys/bin:$TOOLS/klayout:$TOOLS/sak:$PATH"
  # Same order as python3's own sys.path (IIC seeds PYTHONPATH from it): pip packages in
  # /usr/local before Ubuntu's older apt ones. The reverse order made cocotb's embedded Python
  # load Ubuntu's platformdirs without its pytest plugin and every `indie test` failed.
  export PYTHONPATH="$TOOLS/yosys/share/yosys/python3:$TOOLS/klayout/pymod:/usr/local/lib/python3.12/dist-packages:/usr/lib/python3/dist-packages${PYTHONPATH:+:$PYTHONPATH}"
  export LD_LIBRARY_PATH="/opt/indie/solvers/lib:$TOOLS/klayout:$TOOLS/ngspice/lib:$TOOLS/iverilog/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  export UVM_HOME="$TOOLS/verilator/share/uvm"
  # LibreLane's Odb steps need the CMake-built OpenROAD (`openroad -python`).
  export _LLN_OVERRIDE_OPENROAD="${_LLN_OVERRIDE_OPENROAD:-$TOOLS/openroad-librelane/bin/openroad}"
  export PYTHONPYCACHEPREFIX="${PYTHONPYCACHEPREFIX:-/tmp/pycache}"
  # The docker backend may run as an arbitrary uid with no passwd entry and a read-only $HOME.
  if [ ! -w "${HOME:-/nonexistent}" ]; then
    export HOME=/tmp
  fi
  export KLAYOUT_HOME="${KLAYOUT_HOME:-$HOME/.klayout}"
fi
