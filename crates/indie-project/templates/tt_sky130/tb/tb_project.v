// Self-checking testbench. Prints PASS or FAIL; `indie sim` reads that.
`timescale 1ns/1ps
module tb_project;
    reg        clk = 1'b0;
    reg        rst_n = 1'b0;
    reg  [7:0] ui_in = 8'd0;
    wire [7:0] uo_out, uio_out, uio_oe;
    integer    errors = 0;
    integer    i;

    tt_um_example dut (
        .ui_in(ui_in), .uo_out(uo_out), .uio_in(8'd0), .uio_out(uio_out), .uio_oe(uio_oe),
        .ena(1'b1), .clk(clk), .rst_n(rst_n)
    );

    always #10 clk = ~clk;

    initial begin
        $dumpfile("waves.vcd");
        $dumpvars(0, tb_project);
        repeat (3) @(posedge clk);
        #1 rst_n = 1'b1; ui_in = 8'd1;
        for (i = 1; i <= 10; i = i + 1) begin
            @(posedge clk); #1;
            if (uo_out !== i[7:0]) begin
                $display("ERROR: cycle %0d: uo_out=%0d, expected %0d", i, uo_out, i);
                errors = errors + 1;
            end
        end
        ui_in = 8'd0;
        @(posedge clk); #1;
        if (uo_out !== 8'd10) begin
            $display("ERROR: count changed while disabled");
            errors = errors + 1;
        end
        if (errors == 0) $display("PASS: tb_project");
        else             $display("FAIL: tb_project (%0d errors)", errors);
        $finish;
    end
endmodule
