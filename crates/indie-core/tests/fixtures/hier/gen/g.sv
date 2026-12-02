module inv(input logic a, output logic y);
  assign y = ~a;
endmodule
module gtop(input logic [3:0] d, input logic [1:0] sel, output logic [3:0] q, output logic r);
  logic [3:0] mem [0:3];
  logic [3:0] t;
  genvar i;
  generate
    for (i = 0; i < 4; i = i + 1) begin : g
      inv c (.a(d[i]), .y(t[i]));
    end
  endgenerate
  inv arr [1:0] (.a(d[1:0]), .y(q[1:0]));
  always_comb begin
    case (sel)
      2'd0: r = t[0];
      default: r = t[sel];
    endcase
    q[3:2] = {t[3], t[2]};
    mem[sel] = d;
  end
  wire w = d[0] & d[1];
  wire q2; assign q2 = g[1].c.y;
endmodule
