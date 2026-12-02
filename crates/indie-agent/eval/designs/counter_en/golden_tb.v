`timescale 1ns/1ps
// Golden testbench for counter (enable, wraps). Not shown to the model.
module tb_golden;
    localparam W = 4;
    reg clk = 0, rst_n = 0, en = 0;
    wire [W-1:0] count;
    reg [W-1:0] model = 0;
    integer errors = 0, i;
    counter #(.WIDTH(W)) dut (.clk(clk), .rst_n(rst_n), .en(en), .count(count));
    always #5 clk = ~clk;
    initial begin #200000; $display("FAIL: timeout"); $finish; end

    task check(input [255:0] what);
        begin
            if (count !== model) begin
                errors = errors + 1;
                $display("FAIL: %0s: count=%0d expected %0d", what, count, model);
            end
        end
    endtask

    initial begin
        repeat (3) @(negedge clk);
        check("held in reset");
        rst_n = 1;
        @(negedge clk); check("idle after reset, en=0");
        en = 1;
        for (i = 0; i < 40; i = i + 1) begin
            @(posedge clk); model = model + 1;     // wraps at 2**W like the design must
            @(negedge clk); check("counting");
        end
        en = 0;
        repeat (5) begin @(negedge clk); check("holding with en=0"); end
        en = 1; @(posedge clk); model = model + 1; @(negedge clk); check("resume");
        en = 0; rst_n = 0; #1; model = 0; @(negedge clk); check("reset while counting");
        if (errors == 0) $display("PASS: counter");
        else $display("FAIL: counter had %0d errors", errors);
        $finish;
    end
endmodule
