# {{name}}

An 8-bit counter with a self-checking testbench, created by `indie new`.

```sh
indie doctor   # which tools are available, and from which backend
indie lint     # Verilator (or Icarus) lint
indie sim      # compile and run tb/tb_counter.v; waveform in runs/sim/<time>/waves.vcd
indie synth    # generic Yosys synthesis and cell statistics
```

Each command writes a run directory under `runs/` with the full log and a `run.json`.
