module spi_master #(parameter CLKS_PER_HALF = 2) (
    input clk, input rst_n, input start, input [7:0] tx_data, output reg [7:0] rx_data,
    output reg done, output reg sclk, output mosi, input miso, output reg cs_n
);
    reg [7:0] sh, rx;
    reg [3:0] bits;
    reg [15:0] div;
    reg busy;
    assign mosi = sh[7];
    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin sclk <= 0; cs_n <= 1; done <= 0; busy <= 0; sh <= 0; rx <= 0; rx_data <= 0; bits <= 0; div <= 0; end
        else begin
            done <= 0;
            if (!busy) begin
                if (start) begin busy <= 1; cs_n <= 0; sh <= tx_data; bits <= 0; div <= 0; end
            end else if (div == CLKS_PER_HALF - 1) begin
                div <= 0; sclk <= ~sclk;
                if (!sclk) rx <= {rx[6:0], miso};
                else begin
                    bits <= bits + 1;
                    if (bits == 7) begin busy <= 0; cs_n <= 1; done <= 1; rx_data <= rx; end
                    else sh <= {sh[6:0], 1'b0};
                end
            end else div <= div + 1;
        end
    end
endmodule
