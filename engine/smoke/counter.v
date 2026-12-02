// 8-bit synchronous counter with enable and active-high synchronous reset.
module counter (
    input  wire       clk,
    input  wire       rst,
    input  wire       en,
    output reg  [7:0] count
);
  always @(posedge clk) begin
    if (rst) count <= 8'd0;
    else if (en) count <= count + 8'd1;
  end

`ifdef FORMAL
  reg f_past_valid = 1'b0;
  always @(posedge clk) begin
    f_past_valid <= 1'b1;
    if (f_past_valid) begin
      if ($past(rst)) assert (count == 8'd0);
      else if (!$past(en)) assert (count == $past(count));
      else assert (count == $past(count) + 8'd1);
    end
  end
`endif
endmodule
