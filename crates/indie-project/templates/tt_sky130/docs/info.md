<!---
This file is used to generate your project datasheet. Fill in the sections below.
Images in this folder must be under 512 kb each and 1 MB combined.
-->

## How it works

An 8-bit counter. It counts clock cycles while `ui[0]` is high and shows the value on `uo[7:0]`.
`rst_n` low clears it.

## How to test

Hold `rst_n` low for a few clock cycles, release it, set `ui[0]` high and watch `uo[7:0]` count.

## External hardware

None.
