import { describe, expect, it } from "vitest";

import { projectRelative, shortCommand } from "./api.ts";

const root = "F:\\my_counter";

describe("projectRelative", () => {
  it("strips the project root, case-insensitively", () => {
    expect(projectRelative("F:\\my_counter\\runs\\sim\\1\\waves.vcd", root)).toBe("runs\\sim\\1\\waves.vcd");
    expect(projectRelative("f:\\MY_COUNTER\\rtl\\counter.v", root)).toBe("rtl\\counter.v");
    expect(projectRelative("F:\\my_counter", root)).toBe(".");
  });

  it("leaves paths outside the project alone", () => {
    expect(projectRelative("C:\\iverilog\\bin\\vvp.exe", root)).toBe("C:\\iverilog\\bin\\vvp.exe");
    expect(projectRelative("F:\\my_counter2\\x.v", root)).toBe("F:\\my_counter2\\x.v");
    expect(projectRelative("/home/u/p/x.v", null)).toBe("/home/u/p/x.v");
  });

  it("works with forward-slash roots", () => {
    expect(projectRelative("/home/u/proj/runs/sim/1", "/home/u/proj")).toBe("runs/sim/1");
  });
});

describe("shortCommand", () => {
  it("shows the program name and project-relative paths, including flag-glued ones", () => {
    const argv = [
      "C:\\iverilog\\bin\\iverilog.exe",
      "-g2012",
      "-oF:\\my_counter\\runs\\sim\\20261126-183848\\sim.vvp",
      "-s",
      "tb_counter",
      "F:\\my_counter\\rtl\\counter.v",
      "F:\\my_counter\\tb\\tb_counter.v",
    ];
    expect(shortCommand(argv, root)).toBe(
      "iverilog -g2012 -oruns\\sim\\20261126-183848\\sim.vvp -s tb_counter rtl\\counter.v tb\\tb_counter.v",
    );
  });

  it("keeps Linux paths from WSL and handles no project", () => {
    expect(shortCommand(["/usr/bin/verilator", "--lint-only", "/mnt/f/my_counter/rtl/counter.v"], root)).toBe(
      "verilator --lint-only /mnt/f/my_counter/rtl/counter.v",
    );
    expect(shortCommand(["vvp", "-n", "x.vvp"], null)).toBe("vvp -n x.vvp");
    expect(shortCommand([], root)).toBe("");
  });
});
