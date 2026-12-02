`timescale 1ns/1ps
// Golden testbench for uart_tx (8N1, LSB first). Not shown to the model.
module tb_golden;
    localparam CPB = 8;
    reg clk = 0, rst_n = 0, start = 0;
    reg [7:0] data = 0;
    wire tx, busy;
    integer errors = 0, n, j, w;
    reg fell;
    reg expect_bit;
    uart_tx #(.CLKS_PER_BIT(CPB)) dut (.clk(clk), .rst_n(rst_n), .data(data), .start(start), .tx(tx), .busy(busy));
    always #5 clk = ~clk;
    initial begin #2000000; $display("FAIL: timeout"); $finish; end

    task send(input [7:0] b);
        begin
            @(negedge clk); data = b; start = 1;
            @(negedge clk); start = 0; data = ~b;
            fell = 0; w = 0;
            while (!fell && w < CPB + 4) begin
                if (tx === 1'b0) fell = 1; else begin @(negedge clk); w = w + 1; end
            end
            if (!fell) begin errors = errors + 1; $display("FAIL: tx never fell after start for byte %h", b); end
            else begin
                for (n = 0; n < 10 * CPB; n = n + 1) begin
                    j = n / CPB;
                    if (n % CPB == 2 || n % CPB == 6) begin
                        expect_bit = (j == 0) ? 1'b0 : (j == 9) ? 1'b1 : b[j-1];
                        if (tx !== expect_bit) begin
                            errors = errors + 1;
                            $display("FAIL: byte %h bit slot %0d (cycle %0d): tx=%b expected %b", b, j, n, tx, expect_bit);
                        end
                        if (j <= 8 && busy !== 1'b1) begin
                            errors = errors + 1;
                            $display("FAIL: byte %h busy low during bit slot %0d", b, j);
                        end
                    end
                    @(negedge clk);
                end
                repeat (3) @(negedge clk);
                if (busy !== 1'b0 || tx !== 1'b1) begin
                    errors = errors + 1;
                    $display("FAIL: byte %h not idle after the stop bit (busy=%b tx=%b)", b, busy, tx);
                end
            end
            repeat (3) @(negedge clk);
        end
    endtask

    initial begin
        repeat (4) @(negedge clk);
        rst_n = 1;
        repeat (3) @(negedge clk);
        if (tx !== 1'b1 || busy !== 1'b0) begin errors = errors + 1; $display("FAIL: not idle after reset (tx=%b busy=%b)", tx, busy); end
        send(8'h55); send(8'hA3); send(8'hFF); send(8'h00); send(8'h81);
        if (errors == 0) $display("PASS: uart_tx");
        else $display("FAIL: uart_tx had %0d errors", errors);
        $finish;
    end
endmodule
