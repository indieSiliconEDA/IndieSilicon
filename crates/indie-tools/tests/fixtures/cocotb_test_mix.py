import cocotb
from cocotb import test
from cocotb.clock import Clock
from cocotb.triggers import Timer


@cocotb.test()
async def passes(dut):
    """A passing test."""
    await Timer(1, unit="ns")


@cocotb.test(
    skip=True,
)
async def skipped(dut):
    pass


@cocotb.test(expect_fail=True)
async def expected_failure(dut):
    assert False, "expected"


@cocotb.test()
async def fails_assert(dut):
    await Timer(1, unit="ns")
    assert 1 + 1 == 3, "math is hard"


@cocotb.test()
async def raises(dut):
    raise ValueError("boom <&> \"quoted\"")


@cocotb.test
async def bare_decorator(dut):
    await Timer(1, unit="ns")


@cocotb.parametrize(width=[1, 2])
@cocotb.test()
async def param(dut, width):
    await Timer(width, unit="ns")
