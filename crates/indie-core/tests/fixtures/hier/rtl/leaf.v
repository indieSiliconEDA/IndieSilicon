module leaf #(parameter W = 4) (
    input  wire         clk,
    input  wire         en,
    output reg  [W-1:0] q
);
    wire [W-1:0] next;
    assign next = q + 1'b1;
    always @(posedge clk) begin
        if (en)
            q <= next;
    end
endmodule
