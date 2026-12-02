`timescale 1ns/1ps
// Golden testbench for sync_fifo (first-word-fall-through). Not shown to the model.
module tb_golden;
    localparam W = 8, D = 4;
    reg clk = 0, rst_n = 0, wr_en = 0, rd_en = 0;
    reg [W-1:0] din = 0;
    wire [W-1:0] dout;
    wire full, empty;
    reg [W-1:0] mem [0:D-1];
    integer rp = 0, wp = 0, cnt = 0, errors = 0, i, phase_end;
    reg [W-1:0] seed_val = 8'h11;
    sync_fifo #(.WIDTH(W), .DEPTH(D)) dut (.clk(clk), .rst_n(rst_n), .wr_en(wr_en), .din(din), .rd_en(rd_en),
                                           .dout(dout), .full(full), .empty(empty));
    always #5 clk = ~clk;
    initial begin #2000000; $display("FAIL: timeout"); $finish; end

    // reference model, updated at the same clock edge from inputs that are stable there
    always @(posedge clk) if (rst_n) begin : model
        reg do_wr, do_rd;
        do_wr = wr_en && (cnt < D);
        do_rd = rd_en && (cnt > 0);
        if (do_wr) begin mem[wp] = din; wp = (wp + 1) % D; end
        if (do_rd) rp = (rp + 1) % D;
        cnt = cnt + (do_wr ? 1 : 0) - (do_rd ? 1 : 0);
    end

    task check(input [255:0] what);
        begin
            if (full !== (cnt == D) || empty !== (cnt == 0)) begin
                errors = errors + 1;
                $display("FAIL: %0s: full=%b empty=%b but model holds %0d of %0d", what, full, empty, cnt, D);
            end else if (cnt > 0 && dout !== mem[rp]) begin
                errors = errors + 1;
                $display("FAIL: %0s: dout=%h expected %h", what, dout, mem[rp]);
            end
        end
    endtask

    task step(input w, input r);
        begin
            @(negedge clk);
            wr_en = w; rd_en = r;
            seed_val = seed_val + 8'h1D; din = seed_val;
            @(negedge clk);
            check("after a clock edge");
        end
    endtask

    initial begin
        repeat (3) @(negedge clk);
        rst_n = 1;
        @(negedge clk); check("after reset");
        for (i = 0; i < D + 3; i = i + 1) step(1, 0);     // fill, then write into a full fifo
        for (i = 0; i < D + 3; i = i + 1) step(0, 1);     // drain, then read an empty fifo
        step(1, 1);                                       // both while empty: only the write happens
        for (i = 0; i < 3; i = i + 1) step(1, 0);
        for (i = 0; i < 6; i = i + 1) step(1, 1);         // both while partly full and while full
        for (i = 0; i < 120; i = i + 1) step($random, $random);
        @(negedge clk); wr_en = 0; rd_en = 0; rst_n = 0; #1; wp = 0; rp = 0; cnt = 0;
        @(negedge clk); check("reset empties the fifo");
        if (errors == 0) $display("PASS: sync_fifo");
        else $display("FAIL: sync_fifo had %0d errors", errors);
        $finish;
    end
endmodule
