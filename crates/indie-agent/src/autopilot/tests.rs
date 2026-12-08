//! The adapter and the whole engine with a scripted provider: the model writes a UART
//! transmitter and a testbench, the first attempt has a bug the (fake) simulator catches, and a
//! repair fixes it. The `#[ignore]` test does the same with real Icarus.

use std::sync::Arc;
use std::time::Duration;

use indie_core::autopilot::{
    ApproveAll, Author, AuthorError, AutopilotEvent, Budget, CoreSteps, Io, ModelTask, Outcome,
    Purpose, Request, SYSTEM_PROMPT, SignoffInfo, Step, StepContext, StepOutcome, StepRunner,
};
use indie_core::{CancelToken, Workspace};
use indie_core::{Diagnostic, Severity};
use serde_json::json;

use super::*;
use crate::testing::{ScriptedProvider, Step as Script};

const GOOD_RTL: &str = "\
module uart_tx #(parameter CLKS_PER_BIT = 4) (
    input  wire       clk,
    input  wire       rst,
    input  wire       start,
    input  wire [7:0] data,
    output reg        tx,
    output wire       busy
);
    localparam IDLE = 2'd0, START = 2'd1, DATA = 2'd2, STOP = 2'd3;
    reg [1:0]  state;
    reg [15:0] clk_cnt;
    reg [2:0]  bit_idx;
    reg [7:0]  shreg;
    assign busy = (state != IDLE);
    always @(posedge clk) begin
        if (rst) begin
            state <= IDLE; tx <= 1'b1; clk_cnt <= 0; bit_idx <= 0; shreg <= 0;
        end else begin
            case (state)
                IDLE: begin
                    tx <= 1'b1; clk_cnt <= 0; bit_idx <= 0;
                    if (start) begin shreg <= data; tx <= 1'b0; state <= START; end
                end
                START: if (clk_cnt == CLKS_PER_BIT - 1) begin
                    clk_cnt <= 0; tx <= shreg[BITSEL_0]; state <= DATA;
                end else clk_cnt <= clk_cnt + 1;
                DATA: if (clk_cnt == CLKS_PER_BIT - 1) begin
                    clk_cnt <= 0;
                    if (bit_idx == 3'd7) begin tx <= 1'b1; state <= STOP; end
                    else begin bit_idx <= bit_idx + 1; tx <= shreg[BITSEL_NEXT]; end
                end else clk_cnt <= clk_cnt + 1;
                STOP: if (clk_cnt == CLKS_PER_BIT - 1) state <= IDLE;
                      else clk_cnt <= clk_cnt + 1;
            endcase
        end
    end
endmodule
";

const TB: &str = "\
`timescale 1ns/1ps
module tb_uart_tx;
    reg clk = 0, rst = 1, start = 0;
    reg [7:0] data = 0;
    wire tx, busy;
    integer errors = 0, i;
    uart_tx #(.CLKS_PER_BIT(4)) dut (.clk(clk), .rst(rst), .start(start), .data(data), .tx(tx), .busy(busy));
    always #5 clk = ~clk;
    task send_and_check(input [7:0] b);
        begin
            @(posedge clk); #1 data = b; start = 1;
            @(negedge tx);
            #1 start = 0;
            repeat (2) @(posedge clk);
            if (tx !== 1'b0) begin $display(\"ERROR: start bit\"); errors = errors + 1; end
            for (i = 0; i < 8; i = i + 1) begin
                repeat (4) @(posedge clk);
                if (tx !== b[i]) begin
                    $display(\"ERROR: byte %h bit %0d: got %b\", b, i, tx);
                    errors = errors + 1;
                end
            end
            repeat (4) @(posedge clk);
            if (tx !== 1'b1) begin $display(\"ERROR: stop bit\"); errors = errors + 1; end
            wait (!busy);
        end
    endtask
    initial begin
        repeat (3) @(posedge clk);
        #1 rst = 0;
        send_and_check(8'hB4);
        send_and_check(8'h6A);
        if (errors == 0) $display(\"PASS: tb_uart_tx\");
        else $display(\"FAIL: tb_uart_tx (%0d errors)\", errors);
        $finish;
    end
endmodule
";

/// LSB first is right; the buggy design sends the most significant bit first.
fn rtl(buggy: bool) -> String {
    let (a, b) = if buggy {
        ("7", "7 - (bit_idx + 1)")
    } else {
        ("0", "bit_idx + 1")
    };
    GOOD_RTL.replace("BITSEL_0", a).replace("BITSEL_NEXT", b)
}

fn tb() -> String {
    TB.to_string()
}

fn propose(id: &str, path: &str, content: &str) -> Script {
    Script::tool_use(
        id,
        "propose_edit",
        &json!({"path": path, "new_content": content, "rationale": "uart"}).to_string(),
        None,
    )
}

fn project(root: &std::path::Path, extra: &str) -> Workspace {
    indie_project::templates::create(root, "demo", "blank").unwrap();
    // An RTL-only project: the autopilot writes the testbench itself.
    std::fs::remove_dir_all(root.join("tb")).unwrap();
    std::fs::write(
        root.join("indie.toml"),
        format!(
            "[project]\nname = \"demo\"\ntop = \"uart_tx\"\n[lint]\ntool = \"icarus\"\n{extra}"
        ),
    )
    .unwrap();
    // the blank template's placeholder module would clash with nothing, but keep the tree clean
    let _ = std::fs::remove_file(root.join("rtl/top.sv"));
    Workspace::open(root).unwrap()
}

/// A simulator stand-in: it "fails" when the design sends the MSB first.
struct FakeSteps;
impl StepRunner for FakeSteps {
    fn run(&self, step: Step, ws: &Workspace, _: &StepContext<'_>) -> anyhow::Result<StepOutcome> {
        let text =
            std::fs::read_to_string(ws.project.root().join("rtl/uart_tx.v")).unwrap_or_default();
        let bad = step == Step::Sim && text.contains("7 - (bit_idx + 1)");
        Ok(StepOutcome {
            ok: !bad,
            summary: if bad {
                "FAIL: tb_uart_tx (16 errors)".into()
            } else {
                format!("{} ok", step.name())
            },
            diagnostics: if bad {
                vec![Diagnostic::new(
                    Severity::Error,
                    "vvp",
                    "ERROR: byte a5 bit 0: got 1",
                )]
            } else {
                vec![]
            },
            log_tail: if bad {
                "ERROR: byte a5 bit 0: got 1".into()
            } else {
                String::new()
            },
            signoff: (step == Step::Signoff).then_some(SignoffInfo { ready: false }),
            ..Default::default()
        })
    }
}

fn task(root: &std::path::Path, deadline: Duration) -> ModelTask {
    ModelTask {
        root: root.to_path_buf(),
        purpose: Purpose::Write,
        step: None,
        system: SYSTEM_PROMPT.to_string(),
        prompt: "write it".into(),
        deadline,
    }
}

#[test]
fn the_author_sees_only_read_tools_and_propose_edit_and_cannot_run_a_step() {
    let tmp = tempfile::tempdir().unwrap();
    let _ws = project(&tmp.path().join("p"), "");
    let provider = Arc::new(ScriptedProvider::new(vec![
        // the model tries to run the simulator and the flow itself
        Script::tool_use("a", "simulate", "{}", None),
        Script::tool_use("b", "run_flow", "{}", None),
        propose("c", "rtl/uart_tx.v", &rtl(false)),
        Script::text("done"),
    ]));
    let mut author = ProviderAuthor::new(provider.clone(), 4000);
    let mut live = Vec::new();
    let reply = author
        .author(
            &task(&tmp.path().join("p"), Duration::from_secs(30)),
            &CancelToken::new(),
            &mut |a| live.push(a),
        )
        .unwrap();
    // what the model did reaches the Monitor as it happens: each call, its result, the text
    let calls: Vec<&str> = live
        .iter()
        .filter_map(|a| match a {
            ModelActivity::ToolCall { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(calls, ["simulate", "run_flow", "propose_edit"]);
    let results = live
        .iter()
        .filter(|a| matches!(a, ModelActivity::ToolResult { .. }))
        .count();
    assert_eq!(results, 3);
    assert_eq!(
        live.last(),
        Some(&ModelActivity::Text {
            text: "done".into()
        })
    );

    let reqs = provider.requests();
    let mut names: Vec<_> = reqs[0].tools.iter().map(|t| t.name.as_str()).collect();
    names.sort_unstable();
    let mut want = AUTHOR_TOOLS.to_vec();
    want.sort_unstable();
    assert_eq!(names, want);
    assert_eq!(reply.edits.len(), 1, "the refused calls produced nothing");
    assert!(
        !tmp.path().join("p/runs/sim").exists() && !tmp.path().join("p/runs/flow").exists(),
        "nothing ran"
    );
    assert!(
        !tmp.path().join("p/rtl/uart_tx.v").exists(),
        "a proposal is not a write"
    );
    // the refusal was reported back to the model, not run
    let history = serde_json::to_string(&reqs.last().unwrap().messages).unwrap();
    assert!(history.contains("not an available tool"), "{history}");
}

#[test]
fn a_buggy_first_attempt_is_caught_and_repaired_through_the_provider() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    let mut ws = project(&root, "");
    let provider = Arc::new(ScriptedProvider::new(vec![
        propose("1", "rtl/uart_tx.v", &rtl(true)),
        propose("2", "tb/tb_uart_tx.v", &tb()),
        Script::text("I proposed the design and its testbench."),
        propose("3", "rtl/uart_tx.v", &rtl(false)),
        Script::text("Sent the bits LSB first."),
    ]));
    let mut author = ProviderAuthor::new(provider.clone(), 4000);
    let mut events = Vec::new();
    let mut sink = |e: &AutopilotEvent| events.push(e.clone());
    let mut req = Request::new(Some("build me a UART transmitter".into()));
    req.provider = "scripted".into();
    req.model = "scripted".into();
    let record = indie_core::autopilot::run(
        &mut ws,
        &req,
        &Budget::default(),
        Io {
            author: Some(&mut author),
            approver: &mut ApproveAll,
            runner: &FakeSteps,
            sink: &mut sink,
            cancel: CancelToken::new(),
        },
    )
    .unwrap();

    assert_eq!(record.outcome, Outcome::Succeeded, "{}", record.report);
    assert_eq!(record.model_calls.len(), 2);
    assert_eq!(record.approvals.len(), 2);
    let sims: Vec<bool> = record
        .steps
        .iter()
        .filter(|s| s.step == Step::Sim)
        .map(|s| s.ok)
        .collect();
    assert_eq!(sims, [false, true]);
    let on_disk = std::fs::read_to_string(root.join("rtl/uart_tx.v")).unwrap();
    assert!(!on_disk.contains("7 - (bit_idx + 1)"));
    assert!(root.join("tb/tb_uart_tx.v").is_file());
    // the repair request carried the failure and the file, and the tool list stayed small
    let reqs = provider.requests();
    let repair = serde_json::to_string(&reqs[3].messages[0]).unwrap();
    assert!(
        repair.contains("got 1") && repair.contains("rtl/uart_tx.v"),
        "{repair}"
    );
    assert!(reqs.iter().all(|r| r.tools.len() == AUTHOR_TOOLS.len()));
    // rule 5, end to end: no PDK here, and still nothing about tapeout in what the model saw
    let all = serde_json::to_string(
        &reqs
            .iter()
            .map(|r| (&r.system_prompt, &r.messages))
            .collect::<Vec<_>>(),
    )
    .unwrap()
    .to_lowercase();
    assert!(!all.contains("tapeout"));
}

#[test]
fn a_hung_model_times_out_and_cancel_stops_it() {
    let tmp = tempfile::tempdir().unwrap();
    let _ws = project(&tmp.path().join("p"), "");
    let mk = || ProviderAuthor::new(Arc::new(ScriptedProvider::new(vec![Script::hang()])), 1000);
    let t0 = std::time::Instant::now();
    let r = mk().author(
        &task(&tmp.path().join("p"), Duration::from_millis(300)),
        &CancelToken::new(),
        &mut |_| {},
    );
    assert!(matches!(r, Err(AuthorError::TimedOut)), "{r:?}");
    assert!(t0.elapsed() < Duration::from_secs(5));

    let cancel = CancelToken::new();
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c.cancel();
    });
    let r = mk().author(
        &task(&tmp.path().join("p"), Duration::from_secs(60)),
        &cancel,
        &mut |_| {},
    );
    assert!(matches!(r, Err(AuthorError::Cancelled)), "{r:?}");
}

/// Real Icarus, no model: the scripted provider writes a buggy UART, real lint and simulation
/// catch it, the repair fixes it. `INDIE_TEST_PATH_PREFIX` can add a directory to PATH
/// (for example `C:\iverilog\bin`):
/// `cargo test -p indie-agent autopilot -- --ignored --nocapture`
#[test]
#[ignore = "needs iverilog and vvp"]
fn real_icarus_catches_the_bug_and_the_repair_passes() {
    if let Ok(prefix) = std::env::var("INDIE_TEST_PATH_PREFIX") {
        let path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ";" } else { ":" };
        // SAFETY: set before any other thread of this test starts reading the environment.
        unsafe { std::env::set_var("PATH", format!("{prefix}{sep}{path}")) };
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("p");
    let mut ws = project(&root, "");
    let provider = Arc::new(ScriptedProvider::new(vec![
        propose("1", "rtl/uart_tx.v", &rtl(true)),
        propose("2", "tb/tb_uart_tx.v", &tb()),
        Script::text("ok"),
        propose("3", "rtl/uart_tx.v", &rtl(false)),
        Script::text("ok"),
    ]));
    let mut author = ProviderAuthor::new(provider, 4000);
    let mut sink = |_: &AutopilotEvent| {};
    let mut req = Request::new(Some("build me a UART transmitter".into()));
    req.until = Step::Sim;
    let record = indie_core::autopilot::run(
        &mut ws,
        &req,
        &Budget::default(),
        Io {
            author: Some(&mut author),
            approver: &mut ApproveAll,
            runner: &CoreSteps::new(),
            sink: &mut sink,
            cancel: CancelToken::new(),
        },
    )
    .unwrap();
    println!("{}", record.report);
    assert_eq!(record.outcome, Outcome::Succeeded, "{}", record.report);
    let sims: Vec<bool> = record
        .steps
        .iter()
        .filter(|s| s.step == Step::Sim)
        .map(|s| s.ok)
        .collect();
    assert_eq!(sims, [false, true]);
}
