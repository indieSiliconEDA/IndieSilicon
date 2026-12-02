#!/usr/bin/env python3
r"""Verify that every tool in the engine image reports the version pinned in versions.lock.

Runs inside the image. Each [[tool]] entry has `checks`, a list of inline tables:
  { argv = ["yosys", "-V"], expect = "^Yosys 0\.71\b" }   run argv, regex must match the output
  { file = "/foss/tools/yosys/SOURCES", contains = "..." }    file must contain the substring
  { present = "make" }                                          executable must be on PATH

Commands are run as argument vectors (never through a shell). Exit status is 0 only if every
check of every tool passes. `--json` prints a machine-readable report.
"""
import json
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path


def run_check(check):
    if "argv" in check:
        try:
            proc = subprocess.run(
                check["argv"], capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL
            )
        except (OSError, subprocess.SubprocessError) as err:
            return False, f"cannot run {check['argv'][0]}: {err}"
        out = (proc.stdout or "") + (proc.stderr or "")
        if re.search(check["expect"], out, re.MULTILINE):
            return True, out.strip().splitlines()[0] if out.strip() else ""
        first = out.strip().splitlines()[0] if out.strip() else "<no output>"
        return False, f"expected /{check['expect']}/, got: {first}"
    if "file" in check:
        path = Path(check["file"])
        if not path.is_file():
            return False, f"{path} is missing"
        text = path.read_text(errors="replace")
        if check["contains"] in text:
            return True, f"{path} contains {check['contains']!r}"
        return False, f"{path} does not contain {check['contains']!r}"
    if "present" in check:
        found = shutil.which(check["present"])
        return (found is not None), found or f"{check['present']} not on PATH"
    return False, f"unknown check kind: {check}"


def main(argv):
    lock_path = Path(next((a for a in argv if not a.startswith("--")), "/opt/indie/versions.lock"))
    as_json = "--json" in argv
    lock = tomllib.loads(lock_path.read_text())
    report, failures = [], 0
    for tool in lock["tool"]:
        results = []
        for check in tool["checks"]:
            ok, detail = run_check(check)
            results.append({"ok": ok, "detail": detail})
            failures += 0 if ok else 1
        report.append({"tool": tool["name"], "version": tool["version"], "results": results})
        if not as_json:
            status = "ok  " if all(r["ok"] for r in results) else "FAIL"
            print(f"{status} {tool['name']:<14} {tool['version']}")
            for r in results:
                if not r["ok"]:
                    print(f"       {r['detail']}")
    if as_json:
        print(json.dumps({"ok": failures == 0, "tools": report}, indent=2))
    else:
        print(f"check-versions: {'PASS' if failures == 0 else 'FAIL'} ({len(report)} tools, {failures} failed checks)")
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
