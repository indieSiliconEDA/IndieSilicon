// Up-counter with synchronous reset and enable, plus formal properties.
`timescale 1ns/1ps
module counter #(
    parameter WIDTH = 8
) (
    input  wire             clk,
    input  wire             rst,
    input  wire             en,
    output reg  [WIDTH-1:0] count
);
    always @(posedge clk) begin
        if (rst)
            count <= {WIDTH{1'b0}};
        else if (en)
            count <= count + 1'b1;
    end

`ifdef FORMAL
    // `indie formal` defines FORMAL; simulation and synthesis never see this block.
    // Start from a known state, as if the chip had just been reset.
    initial assume (count == {WIDTH{1'b0}});

    reg f_past_valid = 1'b0;
    always @(posedge clk)
        f_past_valid <= 1'b1;

    always @(posedge clk) begin
        if (f_past_valid) begin
            // Passes: the counter increments exactly when enabled and not in reset.
            if ($past(rst))
                assert (count == {WIDTH{1'b0}});
            else if ($past(en))
                assert (count == $past(count) + 1'b1);
            else
                assert (count == $past(count));
        end

        // A cover statement: `indie formal` (mode "cover") prints a trace reaching it.
        cover (count == 4);

        // To see a counterexample, uncomment this wrong claim ("the counter never reaches 5")
        // and run `indie formal`. The failing task reports this line and keeps the trace:
        // runs/formal/<time>/formal_bmc/engine_0/trace.vcd
        // assert (count != 5);
    end
`endif
endmodule
