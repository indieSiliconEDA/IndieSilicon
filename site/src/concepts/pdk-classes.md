# PDK classes

A PDK describes one manufacturing process. They are not equal. IndieSilicon sorts them into
classes, and the class decides what you are allowed to do.

| PDK | Node | Flow | Class |
|---|---|---|---|
| sky130 (SkyWater) | 130 nm | LibreLane | **Fab** |
| gf180mcuD (GlobalFoundries) | 180 nm | LibreLane | **Fab** |
| ihp-sg13g2 (IHP) | 130 nm | LibreLane | **Fab** |
| icsprout55 | 55 nm | LibreLane (`--manual-pdk`) | **Fab (experimental)**: test and academic shuttles only |
| ASAP7 | 7 nm | OpenROAD-flow-scripts | **Learning** |
| Nangate45 (FreePDK45) | 45 nm | OpenROAD-flow-scripts | **Learning** |
| GT2N | 2 nm | OpenROAD-flow-scripts | **Learning** |
| OSU025 | 250 nm | OpenROAD-flow-scripts | **Learning** |

`indie pdk list` and `indie pdk info <name>` show the same data, with licences and pinned versions.

## Learning PDKs are never manufacturable

ASAP7, Nangate45, GT2N and OSU025 are predictive or educational. No foundry offers them. So:

- You can run the full flow on them and look at the layout. That is what they are for.
- Reports carry the line "Predictive PDK, not manufacturable".
- `indie signoff` never calls a Learning PDK result ready. Its default gate exits 1 for them.
  `indie signoff --require clean` gates a CI job on "every check passed", with no claim about
  manufacturing.
- `indie tapeout` refuses them before it does anything:

```text
REFUSED at PDK:
  - asap7 is a Learning PDK: designs on it cannot be manufactured, so there is no shuttle package for it
  - Tiny Tapeout does not take asap7 (it takes: sky130A, ihp-sg13g2, gf180mcuD)
There is no override. Fix the reasons and run again.
```

The desktop app does not show tapeout buttons or a "manufacturing-ready" badge for them either.

## "Ready" on a Fab PDK

"Manufacturing-ready" in IndieSilicon means: DRC clean (Magic and KLayout where both exist), LVS
clean, timing met at all corners, no slew, capacitance or fanout violations, antenna clean, and
the shuttle's own precheck passing. A check that did not run counts as a failure, not as a pass.

It does not mean a foundry has accepted the design. There is no open path to commercial signoff,
and the shuttle's own tools decide. A report from IndieSilicon is for you, and it can be wrong
when your tool versions differ from the ones the shuttle uses.
