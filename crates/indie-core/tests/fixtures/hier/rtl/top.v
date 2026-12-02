module top (
    input  wire       clk,
    input  wire       en,
    output wire [3:0] result
);
    mid u_mid (.clk(clk), .en(en), .sum(result));
endmodule
