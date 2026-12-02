// Reference only: proves the golden testbench accepts a correct design. Never shown to a model.
module uart_tx #(parameter CLKS_PER_BIT = 8) (
    input clk, input rst_n, input [7:0] data, input start, output reg tx, output reg busy
);
    reg [3:0] idx;           // 0 start, 1..8 data, 9 stop
    reg [15:0] cnt;
    reg [7:0] sh;
    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin tx <= 1; busy <= 0; idx <= 0; cnt <= 0; sh <= 0; end
        else if (!busy) begin
            if (start) begin busy <= 1; sh <= data; idx <= 0; cnt <= 0; tx <= 0; end
        end else if (cnt == CLKS_PER_BIT - 1) begin
            cnt <= 0;
            if (idx == 9) begin busy <= 0; tx <= 1; end
            else begin
                idx <= idx + 1;
                if (idx == 8) tx <= 1;
                else begin tx <= sh[0]; sh <= {1'b0, sh[7:1]}; end
            end
        end else cnt <= cnt + 1;
    end
endmodule
