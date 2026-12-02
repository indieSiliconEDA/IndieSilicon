`timescale 1ns/1ps
// Golden testbench for spi_master (mode 0, 8 bits, MSB first). Not shown to the model.
module tb_golden;
    localparam CPH = 2;
    reg clk = 0, rst_n = 0, start = 0, miso = 0;
    reg [7:0] tx_data = 0, slave_tx = 0, slave_rx = 0;
    wire [7:0] rx_data;
    wire done, sclk, mosi, cs_n;
    integer errors = 0, rises = 0, falls = 0, dones, t, i, w;
    time last_rise = 0;
    spi_master #(.CLKS_PER_HALF(CPH)) dut (.clk(clk), .rst_n(rst_n), .start(start), .tx_data(tx_data),
        .rx_data(rx_data), .done(done), .sclk(sclk), .mosi(mosi), .miso(miso), .cs_n(cs_n));
    always #5 clk = ~clk;
    initial begin #3000000; $display("FAIL: timeout"); $finish; end

    // the slave: puts its MSB out when chip select falls, then a new bit after each falling sclk edge
    always @(negedge cs_n) begin miso = slave_tx[7]; rises = 0; falls = 0; slave_rx = 0; last_rise = 0; end
    always @(posedge sclk) if (!cs_n) begin
        slave_rx = {slave_rx[6:0], mosi};
        rises = rises + 1;
        if (last_rise != 0 && ($time - last_rise) != 20 * CPH) begin
            errors = errors + 1;
            $display("FAIL: sclk period %0d ns, expected %0d ns", $time - last_rise, 20 * CPH);
        end
        last_rise = $time;
    end
    always @(negedge sclk) if (!cs_n) begin
        falls = falls + 1;
        if (falls < 8) miso = slave_tx[7 - falls];
    end

    task transfer(input [7:0] m, input [7:0] s);
        begin
            tx_data = m; slave_tx = s; dones = 0;
            @(negedge clk); start = 1;
            @(negedge clk); start = 0; tx_data = ~m;
            w = 0;
            while (!done && w < 40 * CPH + 40) begin @(negedge clk); w = w + 1; end
            if (!done) begin errors = errors + 1; $display("FAIL: done never came for byte %h", m); end
            else begin
                if (rx_data !== s) begin errors = errors + 1; $display("FAIL: rx_data=%h expected %h", rx_data, s); end
                @(negedge clk);
                if (done !== 1'b0) begin errors = errors + 1; $display("FAIL: done is longer than one clock cycle"); end
            end
            repeat (3) @(negedge clk);
            if (slave_rx !== m) begin errors = errors + 1; $display("FAIL: slave received %h expected %h", slave_rx, m); end
            if (rises !== 8) begin errors = errors + 1; $display("FAIL: %0d sclk rising edges, expected 8", rises); end
            if (cs_n !== 1'b1 || sclk !== 1'b0) begin errors = errors + 1; $display("FAIL: cs_n=%b sclk=%b after the transfer", cs_n, sclk); end
        end
    endtask

    initial begin
        repeat (4) @(negedge clk);
        rst_n = 1;
        repeat (3) @(negedge clk);
        if (cs_n !== 1'b1 || sclk !== 1'b0) begin errors = errors + 1; $display("FAIL: idle state wrong (cs_n=%b sclk=%b)", cs_n, sclk); end
        transfer(8'hA5, 8'h3C);
        transfer(8'h00, 8'hFF);
        transfer(8'hFF, 8'h00);
        transfer(8'h81, 8'h7E);
        if (errors == 0) $display("PASS: spi_master");
        else $display("FAIL: spi_master had %0d errors", errors);
        $finish;
    end
endmodule
