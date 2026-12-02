#!/usr/bin/env python3
"""Entry point: `python3 run_librelane.py --request request.json`.

Run from a file path (not `-m`) so the directory of this file is on `sys.path` and the
`indie_shim` package next to it is importable without touching PYTHONPATH (the engine sets its
own).
"""

import sys

from indie_shim.librelane_runner import main

if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
