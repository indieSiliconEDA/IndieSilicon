"""cocotb tests for rtl/counter.v. Run them with `indie test` (or `indie test --list`)."""

import cocotb
from cocotb.clock import Clock
from cocotb.triggers import ClockCycles, FallingEdge


async def start(dut):
    """Start a 10 ns clock, then hold reset for two cycles."""
    cocotb.start_soon(Clock(dut.clk, 10, unit="ns").start())
    dut.en.value = 0
    dut.rst.value = 1
    await ClockCycles(dut.clk, 2)
    await FallingEdge(dut.clk)
    dut.rst.value = 0


@cocotb.test()
async def reset_clears_count(dut):
    await start(dut)
    assert dut.count.value == 0, f"count should be 0 after reset, got {dut.count.value}"


@cocotb.test()
async def counts_up_when_enabled(dut):
    await start(dut)
    dut.en.value = 1
    for expected in range(1, 6):
        await FallingEdge(dut.clk)
        assert int(dut.count.value) == expected, (
            f"expected count {expected}, got {dut.count.value}"
        )


@cocotb.test()
async def holds_when_disabled(dut):
    await start(dut)
    dut.en.value = 1
    await ClockCycles(dut.clk, 3)
    await FallingEdge(dut.clk)
    held = int(dut.count.value)
    dut.en.value = 0
    await ClockCycles(dut.clk, 4)
    await FallingEdge(dut.clk)
    assert int(dut.count.value) == held, "count changed while en = 0"
