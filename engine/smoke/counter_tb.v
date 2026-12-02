`timescale 1ns / 1ps
module counter_tb;
  reg clk = 0;
  reg rst = 1;
  reg en = 0;
  wire [7:0] count;
  integer errors = 0;

  counter dut (.clk(clk), .rst(rst), .en(en), .count(count));

  always #5 clk = ~clk;

  initial begin
    repeat (2) @(posedge clk);
    #1 rst = 0;
    en = 1;
    repeat (10) @(posedge clk);
    #1 if (count !== 8'd10) begin
      $display("FAIL: expected 10, got %0d", count);
      errors = errors + 1;
    end
    en = 0;
    repeat (3) @(posedge clk);
    #1 if (count !== 8'd10) begin
      $display("FAIL: counter moved while disabled: %0d", count);
      errors = errors + 1;
    end
    rst = 1;
    @(posedge clk);
    #1 if (count !== 8'd0) begin
      $display("FAIL: reset did not clear the counter: %0d", count);
      errors = errors + 1;
    end
    if (errors == 0) $display("PASS");
    $finish;
  end
endmodule
