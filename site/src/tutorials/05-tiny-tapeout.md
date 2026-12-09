# 5. Submitting to Tiny Tapeout

**Goal:** prepare a small design for [Tiny Tapeout](https://tinytapeout.com/), a shared shuttle where many
small designs go on one chip.

> **Read this first. This tutorial is only partly verified.**
> The authors ran the first half: creating the project, simulating it, the checklist, and the
> refusals you will meet. They did **not** run Tiny Tapeout's real hardening, the precheck, the
> signoff gate on a Tiny Tapeout run, or the package step end to end, because the download they need
> (a 340 MB PDK version plus about 360 MB of Python packages) timed out on the available connection.
> Those steps are marked **Not verified**, and the commands are the exact ones from the tool's own
> test. Nothing on this page says that a design is ready for tapeout. Only Tiny Tapeout's own
> checks, run by their GitHub action, decide that. IndieSilicon never submits anything for you.

**Needs:** Docker with an image that has LibreLane and the sky130 PDK
([tutorial 3](03-first-gds.md)), `git`, and a GitHub account for the real submission.

## 1. Create the project from the template

```sh
indie templates
indie new my_tile --template tt_sky130
cd my_tile
```

```text
Created my_tile from template 'tt_sky130' in .\my_tile
```

The template is an 8-bit counter laid out the way Tiny Tapeout wants:

```text
my_tile/
  info.yaml          the project description Tiny Tapeout reads (title, author, pinout, tiles)
  src/project.v      the design; the top module must be named tt_um_<something>
  src/config.json    Tiny Tapeout's flow settings for sky130
  docs/info.md       the datasheet text: how it works and how to test it
  tb/tb_project.v    a self-checking testbench that `indie sim` runs
  indie.toml  LICENSE  README.md  .gitignore
```

`indie.toml` points at the sky130A PDK and a 20 ns clock. Tiny Tapeout's own tool sets the real
tile and flow settings. The values in `indie.toml` are what `indie signoff` and the report use.

Variants exist for the other Tiny Tapeout processes: `tt_ihp` and `tt_gf`.

Open `info.yaml`. Change `title`, `author` and `description`. The author field must not be empty,
or Tiny Tapeout's tool stops.

## 2. Simulate

```sh
indie sim
```

```text
  VCD info: dumpfile waves.vcd opened for output.
  PASS: tb_project
sim ok: PASS (vvp, 70 ms)  (0.2s, runs/sim/20261201-070003)
```

## 3. Read the checklist

```sh
indie tapeout tinytapeout --checklist
```

```text
# Submission checklist: Tiny Tapeout

Nothing has been submitted. These are the steps left for you.

## To do

- [ ] **licence**: LICENSE is in the project and the sources may be published.
- [ ] **pinout**: info.yaml `pinout:` names every used ui/uo/uio pin (all 24 keys stay; leave unused ones empty). ...
- [ ] **test-plan**: docs/info.md says how to test the chip, and `test/` (cocotb) passes in RTL and gate-level.
- [ ] **tile-size**: `tiles:` in info.yaml is the size you want to pay for.
- [ ] **submit**: Submit at https://app.tinytapeout.com/ with the project's GitHub repository. ...
- [ ] **deadline**: Check the current shuttle's deadline and price on the Tiny Tapeout site; ...
```

The checklist marks some facts "NOT CONFIRMED: verify against the current docs". Those are facts the
tool's authors could not confirm: for example whether Tiny Tapeout requires your project to be open
source, and every deadline and price. Check them on the Tiny Tapeout site. `indie tapeout --list` prints
the same caveat for the dates:

```text
tinytapeout        Tiny Tapeout  (PDKs: sky130A, ihp-sg13g2, gf180mcuD)
  site: https://tinytapeout.com/   submit: https://app.tinytapeout.com/
  Tiny Tapeout SKY (GDS action tag ttsky26d): deadline unknown; price unknown [not confirmed]
```

## 4. The gate says no, on purpose

Before running the real thing, see what the gate does with a project that has not been built.

```sh
indie signoff
```

```text
error: there is no flow run yet; run `indie flow` first or pass the run directory: ...
```

```sh
indie tapeout tinytapeout --package-only
```

```text
error: the run directory <project>\runs\wokwi does not exist
```

`--package-only` skips Tiny Tapeout's build and packages an existing run. There is none yet. Even
with a run, the PDK check, the signoff gate and the precheck still run. There is **no flag, no
environment variable and no option** that skips the gate.

Now run it without the git setup:

```sh
indie tapeout tinytapeout
```

```text
== wrapping the project for the shuttle
error: Tiny Tapeout's tool needs the project to be a git repository with a remote: run `git init` and `git remote add origin <your GitHub repository URL>`
```

The refusal says what to do. Tiny Tapeout's tool records the remote and the commit of your project.

### A Learning PDK is refused

Change `name = "sky130A"` in `[pdk]` to `asap7` and try again:

```text
REFUSED at PDK:
  - asap7 is a Learning PDK: designs on it cannot be manufactured, so there is no shuttle package for it
  - Tiny Tapeout does not take asap7 (it takes: sky130A, ihp-sg13g2, gf180mcuD)
There is no override. Fix the reasons and run again.
```

Change it back to `sky130A`.

## 5. Harden, check, package (Not verified end to end)

**Not verified.** The authors could not complete these steps. The commands are exactly what the
project's own (ignored) integration test `crates/indie-cli/tests/tapeout_real.rs` runs.

1. Put the project in git, with a remote and a commit (Tiny Tapeout's tool needs all three):

   ```sh
   git init
   git remote add origin https://github.com/<you>/my_tile.git
   git add -A
   git commit -m "first version"
   ```

2. Run the shuttle pipeline. The PDK root must be **writable**, because Tiny Tapeout's LibreLane
   downloads the sky130 PDK version it pins (about 340 MB) into it. A folder inside the project works:

   ```sh
   indie tapeout tinytapeout --pdk-root /work/.indie/tapeout/pdks
   ```

   It does these things in order, and stops at the first one that fails:

   1. checks that the PDK can be manufactured and that Tiny Tapeout takes it (it refuses Learning PDKs);
   2. clones Tiny Tapeout's own tool (`tt-support-tools`, pinned to one commit) into `my_tile/tt`;
   3. runs that tool's `--create-user-config`, `--harden` (LibreLane) and `--create-tt-submission`;
   4. runs the signoff gate on the result (DRC, LVS, timing, antenna, slew and so on);
   5. runs Tiny Tapeout's own precheck, with Python packages installed into `.indie/tapeout/`;
   6. writes a zip with the layout, netlist, reports, `signoff.html`, a checklist and a
      `manifest.json` with a hash of every file (`submitted: false`).

   This downloads from the network (GitHub for the clone and the PDK, PyPI for the Python packages).
   None of it sends your design anywhere.

3. If you already have a Tiny Tapeout run directory (for example from their GitHub action), package
   it without hardening again:

   ```sh
   indie tapeout tinytapeout --package-only --run <run directory> --pdk-root <pdk root>
   ```

Things that may go wrong, from the authors' notes:

- A stock Tiny Tapeout `src/config.json` has `RUN_KLAYOUT_DRC` set to `0`. Then there is no KLayout
  DRC report and the gate refuses the run: "DRC (klayout) did not run". The `tt_*` templates set it to `1`.
  If your project came from Tiny Tapeout's own template, make the same change.
- The precheck here uses different tool versions from the ones Tiny Tapeout pins (Magic 8.3.568,
  KLayout 0.30.4, LibreLane 3.0.14). A pass is a strong hint, not proof.
- A check that did not run counts as a failure, never as a pass.

### Your own design, from the app

A design that did not start from the `tt_*` template can be exported too, on sky130A, ihp-sg13g2 or
gf180mcuD. On a Learning PDK the button does not exist.

1. Open the **Analyze** stage and click **Tiny Tapeout**.
2. Type the GitHub address of the repository you will push to (for example
   `https://github.com/<you>/my_tile`; it is filled in if the project already has a git `origin`) and
   click **Export to Tiny Tapeout**.
3. The app synthesizes the design to read its ports, then shows what it will write, as diffs:
   - a wrapper `src/tt_um_<you>_<design>.v` on Tiny Tapeout's pins: the clock on `clk`, a reset on
     `rst_n` (inverted if yours is active high), inputs on `ui_in` then `uio_in`, outputs on `uo_out`
     then `uio_out`, unused pins tied off;
   - `info.yaml` from Tiny Tapeout's template, your design files copied into `src/`, `indie.toml`'s
     top set to the wrapper, and a `.gitignore`.

   It refuses `inout` ports, more pins than Tiny Tapeout has, and a second clock.
4. **Approve and export** writes the files, runs `git init` if needed, sets `origin`, and commits the
   whole project. Then it runs the steps of section 5 and shows the package with **Open folder**.
   Nothing is pushed. git must know your name and email (`git config --global user.name` and
   `user.email`).

The same from the command line: `indie tapeout tinytapeout --prepare --remote <address>` shows the
diffs, and `--apply` added to it writes and commits them. **Not verified end to end**: the wrapper,
the files and the commit were checked on a real design; the hardening after them was not run.

## 6. Submit (your job)

IndieSilicon does not log in or upload anything. When your local checks look good:

1. Push the repository to GitHub. Tiny Tapeout's official template repository includes a GitHub
   workflow (`.github/workflows/gds.yaml`) that builds the layout and runs their checks. The
   `tt_sky130` template here does **not** ship that file, so copy it from the official template.
   **That workflow's result is what counts.**
2. Submit at <https://app.tinytapeout.com/>, using your repository.
3. Check the deadline and the price on the Tiny Tapeout site first.

## What you learned

- `indie new --template tt_sky130` gives a project in Tiny Tapeout's layout that simulates.
- `indie tapeout` refuses, with reasons, anything that is not ready, and it has no override.
- The checklist lists the steps that stay with you.
- The hardening, precheck and packaging steps were not verified by a real run for this tutorial.
