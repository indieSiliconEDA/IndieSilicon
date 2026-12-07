// Starter testbench: drives clock and reset, then prints PASS. `indie sim` (the Run button) reads
// PASS or FAIL. Add checks here as the design grows; print FAIL when one does not hold.
`timescale 1ns/1ps
module tb_top;
    reg clk = 1'b0;
    reg rst = 1'b1;

    top dut (.clk(clk), .rst(rst));

    always #5 clk = ~clk;

    initial begin
        $dumpfile("waves.vcd");
        $dumpvars(0, tb_top);
        #20 rst = 1'b0;
        #100;
        $display("PASS: tb_top");
        $finish;
    end
endmodule
