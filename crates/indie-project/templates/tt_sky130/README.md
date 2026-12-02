# {{name}}

A Tiny Tapeout project (Verilog). The layout follows Tiny Tapeout's template: `info.yaml`,
`src/`, `docs/info.md`.

```
indie sim                         # self-checking testbench (tb/)
indie tapeout tinytapeout         # Tiny Tapeout's own harness and precheck, then a local package
indie tapeout tinytapeout --package-only   # package an existing run (the gate and precheck still run)
```

`indie tapeout` never submits anything. Submit at https://app.tinytapeout.com/ once the checklist
in the package (`CHECKLIST.md`) is done.

Before you submit: rename the module (it must start with `tt_um_` and be unique), update the top
in `indie.toml` and `info.yaml`, and fill in the pinout in `info.yaml`. Tiny Tapeout projects must
be open source: keep the LICENSE file (Apache-2.0).
