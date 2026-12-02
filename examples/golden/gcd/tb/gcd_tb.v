// Self-checking testbench for gcd: a few fixed cases and 200 random ones against a software
// model. Prints PASS or FAIL.
`timescale 1ns/1ps
module gcd_tb;
    localparam W = 16;
    reg          clk = 0;
    reg          reset = 1;
    reg          req_val = 0;
    wire         req_rdy;
    reg  [W-1:0] req_a = 0;
    reg  [W-1:0] req_b = 0;
    wire         resp_val;
    reg          resp_rdy = 0;
    wire [W-1:0] resp_data;

    gcd #(.W(W)) dut (
        .clk(clk), .reset(reset),
        .req_val(req_val), .req_rdy(req_rdy), .req_a(req_a), .req_b(req_b),
        .resp_val(resp_val), .resp_rdy(resp_rdy), .resp_data(resp_data)
    );

    always #5 clk = ~clk;

    integer errors = 0;

    function [W-1:0] model(input [W-1:0] x, input [W-1:0] y);
        reg [W-1:0] p, q, t;
        begin
            p = x; q = y;
            while (q != 0) begin
                t = p % q;
                p = q;
                q = t;
            end
            model = p;
        end
    endfunction

    task check(input [W-1:0] x, input [W-1:0] y);
        reg [W-1:0] want;
        integer guard;
        begin
            want = model(x, y);
            @(negedge clk);
            while (!req_rdy) @(negedge clk);
            req_a = x; req_b = y; req_val = 1;
            @(negedge clk);
            req_val = 0;
            guard = 0;
            while (!resp_val && guard < 100000) begin
                @(negedge clk);
                guard = guard + 1;
            end
            if (!resp_val || resp_data !== want) begin
                $display("FAIL gcd(%0d,%0d): got %0d (valid=%b), want %0d", x, y, resp_data, resp_val, want);
                errors = errors + 1;
            end
            resp_rdy = 1;
            @(negedge clk);
            resp_rdy = 0;
        end
    endtask

    integer i;
    initial begin
        repeat (3) @(negedge clk);
        reset = 0;
        check(12, 18);
        check(17, 5);
        check(100, 0);
        check(0, 0);
        check(48, 48);
        check(65535, 255);
        for (i = 0; i < 200; i = i + 1) check($random, $random);
        if (errors == 0) $display("PASS");
        else $display("FAIL: %0d errors", errors);
        $finish;
    end
endmodule
