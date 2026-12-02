// gcd: iterative greatest common divisor, subtract-and-swap (Euclid).
//
// Handshake: a request (req_val & req_rdy) loads a and b. The unit then runs until the result
// is ready, raises resp_val, and returns to idle when the consumer takes it (resp_val &
// resp_rdy). gcd(0, 0) and gcd(x, 0) return x.
module gcd #(
    parameter W = 16
) (
    input  wire         clk,
    input  wire         reset,
    input  wire         req_val,
    output wire         req_rdy,
    input  wire [W-1:0] req_a,
    input  wire [W-1:0] req_b,
    output wire         resp_val,
    input  wire         resp_rdy,
    output wire [W-1:0] resp_data
);
    localparam IDLE = 2'd0, CALC = 2'd1, DONE = 2'd2;

    reg [1:0]   state;
    reg [W-1:0] a;
    reg [W-1:0] b;

    wire b_zero = (b == {W{1'b0}});
    wire a_lt_b = (a < b);

    assign req_rdy   = (state == IDLE);
    assign resp_val  = (state == DONE);
    assign resp_data = a;

    always @(posedge clk) begin
        if (reset) begin
            state <= IDLE;
            a     <= {W{1'b0}};
            b     <= {W{1'b0}};
        end else begin
            case (state)
                IDLE: begin
                    if (req_val) begin
                        a     <= req_a;
                        b     <= req_b;
                        state <= CALC;
                    end
                end
                CALC: begin
                    if (b_zero) begin
                        state <= DONE;
                    end else if (a_lt_b) begin
                        a <= b;          // swap
                        b <= a;
                    end else begin
                        a <= a - b;
                    end
                end
                DONE: begin
                    if (resp_rdy) state <= IDLE;
                end
                default: state <= IDLE;
            endcase
        end
    end
endmodule
