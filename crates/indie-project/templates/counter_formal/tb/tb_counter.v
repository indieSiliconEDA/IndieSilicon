// Self-checking testbench. Prints PASS or FAIL; `indie sim` reads that.
`timescale 1ns/1ps
module tb_counter;
    reg        clk = 1'b0;
    reg        rst = 1'b1;
    reg        en  = 1'b0;
    wire [7:0] count;
    integer    errors = 0;
    integer    i;

    counter #(.WIDTH(8)) dut (.clk(clk), .rst(rst), .en(en), .count(count));

    always #5 clk = ~clk;

    initial begin
        $dumpfile("waves.vcd");
        $dumpvars(0, tb_counter);

        @(posedge clk); #1 rst = 1'b0; en = 1'b1;
        for (i = 1; i <= 20; i = i + 1) begin
            @(posedge clk); #1;
            if (count !== i[7:0]) begin
                $display("ERROR: cycle %0d: count=%0d, expected %0d", i, count, i);
                errors = errors + 1;
            end
        end

        en = 1'b0;
        @(posedge clk); #1;
        if (count !== 8'd20) begin
            $display("ERROR: count changed while disabled (count=%0d)", count);
            errors = errors + 1;
        end

        if (errors == 0) $display("PASS: tb_counter");
        else             $display("FAIL: tb_counter (%0d errors)", errors);
        $finish;
    end
endmodule
