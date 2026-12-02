# {{name}}

An 8-bit counter with cocotb (Python) tests, created by `indie new`.

```sh
pip install cocotb   # once, in the Python that runs the tests
indie test --list    # the tests, found without running anything
indie test           # build rtl/ with Icarus and run tests/test_counter.py
indie test reset_clears_count   # run one test
```

`indie test` looks for the interpreter in `[test] python` in `indie.toml`, then the
`INDIE_PYTHON` environment variable, then `python3`, then `python`. Point it at a virtual
environment (`python = ".venv/Scripts/python.exe"`) if cocotb isn't installed globally.

Each run writes `runs/test/<time>/` with the full log, cocotb's `results.xml` and a `run.json`
holding per-test results.
