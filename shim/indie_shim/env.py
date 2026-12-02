"""Makes the tool directories of the engine visible to LibreLane's child processes.

`docker run <image> python3 ...` and `wsl -e python3 ...` do not run a login shell, so PATH
lacks the EDA tools. The engine image (9B) ships launchers that fix this, but the shim must
also work against a plain IIC-OSIC-TOOLS install, so it mirrors `engine/env.sh` here. It is
idempotent and does nothing when the tools directory does not exist.

It never reads PDK_ROOT: the PDK location comes from the request (ADR-013).
"""

from __future__ import annotations

import os
from typing import MutableMapping, Optional

DEFAULT_TOOLS = "/foss/tools"


def prepare_environment(environ: Optional[MutableMapping[str, str]] = None) -> bool:
    """Returns True when the tools directory exists and the environment was adjusted."""
    env = os.environ if environ is None else environ
    tools = env.get("TOOLS") or DEFAULT_TOOLS
    if not os.path.isdir(tools):
        return False
    env["TOOLS"] = tools

    def prepend(var: str, dirs: list) -> None:
        current = [p for p in env.get(var, "").split(os.pathsep) if p]
        new = [d for d in dirs if d not in current and os.path.isdir(d)]
        env[var] = os.pathsep.join(new + current)

    # openroad-librelane first: LibreLane's Odb steps need the CMake build of OpenROAD.
    prepend(
        "PATH",
        [
            f"{tools}/openroad-librelane/bin",
            f"{tools}/bin",
            f"{tools}/yosys/bin",
            f"{tools}/klayout",
            f"{tools}/sak",
        ],
    )
    prepend("PYTHONPATH", [f"{tools}/yosys/share/yosys/python3", f"{tools}/klayout/pymod"])
    prepend("LD_LIBRARY_PATH", [f"{tools}/klayout", f"{tools}/ngspice/lib"])
    override = f"{tools}/openroad-librelane/bin/openroad"
    if os.path.isfile(override):
        env.setdefault("_LLN_OVERRIDE_OPENROAD", override)
    if not os.access(env.get("HOME", "/nonexistent"), os.W_OK):
        env["HOME"] = "/tmp"
    return True
