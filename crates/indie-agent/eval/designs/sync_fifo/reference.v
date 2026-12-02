module sync_fifo #(parameter WIDTH = 8, parameter DEPTH = 4) (
    input clk, input rst_n, input wr_en, input [WIDTH-1:0] din, input rd_en,
    output [WIDTH-1:0] dout, output full, output empty
);
    reg [WIDTH-1:0] mem [0:DEPTH-1];
    integer rp, wp, cnt;
    assign full = (cnt == DEPTH);
    assign empty = (cnt == 0);
    assign dout = mem[rp];
    wire do_wr = wr_en && !full;
    wire do_rd = rd_en && !empty;
    always @(posedge clk or negedge rst_n) begin
        if (!rst_n) begin rp <= 0; wp <= 0; cnt <= 0; end
        else begin
            if (do_wr) begin mem[wp] <= din; wp <= (wp + 1) % DEPTH; end
            if (do_rd) rp <= (rp + 1) % DEPTH;
            cnt <= cnt + (do_wr ? 1 : 0) - (do_rd ? 1 : 0);
        end
    end
endmodule
