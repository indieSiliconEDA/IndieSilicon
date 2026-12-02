# {{name}}

An 8-bit counter with formal properties, created by `indie new --template counter_formal`.

```sh
indie formal   # SymbiYosys: bmc, prove and cover tasks from [formal] in indie.toml
indie sim      # the same RTL still simulates: the properties sit inside `ifdef FORMAL
```

`rtl/counter.v` holds an `assert` that passes and a `cover` statement. To see a counterexample,
uncomment the last `assert` (`count != 5`) and run `indie formal` again: the `bmc` task fails,
the error points at that line, and the trace is kept as `trace.vcd` under `runs/formal/`.
Open it in a waveform viewer to see how the counter reached 5.

Needs `sby`, `yosys` and a solver (yices). `indie doctor` shows what was found; OSS CAD Suite
provides all of them.
