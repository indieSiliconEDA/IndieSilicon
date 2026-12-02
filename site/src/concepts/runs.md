# Runs and the run store

Every operation that runs a tool writes a folder:

```text
runs/<operation>/<timestamp>/
    log.txt      the full log
    run.json     the record: result, summary, commands, diagnostics, metrics, artifacts
    ...          operation-specific files (waves.vcd, netlist.v, schematic.json, ...)
runs/<operation>/latest      a text file holding the name of the newest run
```

Run folders are not edited after the run. A new run makes a new folder. The `latest` file is
plain text (not a symlink), so it works the same on every OS.

`run.json` holds what the human output shows, plus the exact argument list of every tool that was
started. `--json` on any command prints the same record.

## Looking at runs

```sh
indie runs                      # list runs of every operation
indie runs sim                  # only simulations
indie runs diff sim/latest~1 sim/latest    # compare two runs
indie runs prune --keep 5       # delete all but the newest 5 of each operation
indie status                    # the five stages: design, verify, synthesize, implement, analyze
```

`indie status` and the desktop app's stage bar read only the run store. They do not run tools.

A flow run (`runs/flow/<timestamp>/`) holds one folder per LibreLane step, plus `config.json` and
`reproduce.txt`. The reproduce file has the command that starts the same run by hand.
