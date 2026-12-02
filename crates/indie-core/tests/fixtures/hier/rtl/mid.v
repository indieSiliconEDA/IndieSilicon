module mid (
    input  wire       clk,
    input  wire       en,
    output wire [3:0] sum
);
    wire [3:0] a;
    wire [3:0] b;
    leaf #(.W(4)) u_a (.clk(clk), .en(en), .q(a));
    leaf #(.W(4)) u_b (.clk(clk), .en(~en), .q(b));
    assign sum = a ^ b;
endmodule
