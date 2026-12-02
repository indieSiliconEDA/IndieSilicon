//! `indie fmt` against a real Verible. `#[ignore]`d: needs `verible-verilog-format` on
//! PATH or in `INDIE_TOOL_PATH`. Run with `cargo test -p indie-lsp --test real_fmt -- --ignored`.

use std::fs;

use indie_core::Workspace;
use indie_lsp::fmt::{FileStatus, FmtOptions, format_files};

const TOML: &str = "[project]\nname = \"x\"\ntop = \"a\"\n";
const MESSY: &str = "module  a(input wire x,output wire y);assign y=x;\nendmodule\n";
const NEAT: &str =
    "module a (\n    input  wire x,\n    output wire y\n);\n  assign y = x;\nendmodule\n";

#[test]
#[ignore = "needs verible-verilog-format"]
fn check_write_and_error_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(tmp.path()).unwrap().join("my chip");
    fs::create_dir_all(root.join("rtl")).unwrap();
    fs::write(root.join("indie.toml"), TOML).unwrap();
    let messy = root.join("rtl/messy.sv");
    let neat = root.join("rtl/neat.sv");
    let broken = root.join("rtl/broken.sv");
    let crlf = root.join("rtl/crlf.sv");
    fs::write(&messy, MESSY).unwrap();
    fs::write(&neat, NEAT).unwrap();
    fs::write(&broken, "module a(input x;;; endmodule\n").unwrap();
    fs::write(&crlf, MESSY.replace('\n', "\r\n")).unwrap();
    let ws = Workspace::open(&root).unwrap();
    let all = vec![messy.clone(), neat.clone(), broken.clone(), crlf.clone()];

    let check = format_files(
        &ws,
        &all,
        &FmtOptions {
            check: true,
            ..Default::default()
        },
    )
    .unwrap();
    let status = |r: &indie_lsp::fmt::FmtReport, p: &std::path::Path| {
        r.files.iter().find(|f| f.path == p).unwrap().status
    };
    assert!(!check.ok);
    assert_eq!(status(&check, &messy), FileStatus::WouldReformat);
    assert_eq!(status(&check, &neat), FileStatus::Unchanged);
    assert_eq!(status(&check, &broken), FileStatus::Error);
    assert_eq!(
        fs::read_to_string(&messy).unwrap(),
        MESSY,
        "check must not write"
    );
    let d = &check.diagnostics[0];
    assert_eq!(
        (d.file.as_deref(), d.line, d.column),
        (Some(broken.as_path()), Some(1), Some(17))
    );

    let write = format_files(&ws, &all, &FmtOptions::default()).unwrap();
    assert!(!write.ok, "the broken file still fails the run");
    assert_eq!(status(&write, &messy), FileStatus::Formatted);
    assert_eq!(fs::read_to_string(&messy).unwrap(), NEAT);
    assert_eq!(
        fs::read_to_string(&crlf).unwrap(),
        NEAT.replace('\n', "\r\n"),
        "CRLF files keep CRLF"
    );
    assert_eq!(
        fs::read_to_string(&broken).unwrap(),
        "module a(input x;;; endmodule\n",
        "unformattable files are left alone"
    );

    let again = format_files(
        &ws,
        &[messy, neat, crlf],
        &FmtOptions {
            check: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(again.ok, "{:?}", again.summary);
}
