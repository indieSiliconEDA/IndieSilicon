use super::*;
use crate::schematic::PortInfo;
use serde_json::json;

fn port(name: &str, direction: &str, width: usize) -> PortInfo {
    PortInfo {
        name: name.into(),
        direction: direction.into(),
        width,
        src: Vec::new(),
    }
}

fn module(ports: Vec<PortInfo>) -> ModuleInfo {
    ModuleInfo {
        name: "bcd_counter".into(),
        is_top: true,
        blackbox: false,
        src: Vec::new(),
        cells: Vec::new(),
        ports,
        nets: Vec::new(),
    }
}

fn bcd() -> ModuleInfo {
    module(vec![
        port("clk", "input", 1),
        port("rst", "input", 1),
        port("clear_btn", "input", 1),
        port("count", "output", 4),
    ])
}

#[test]
fn the_bcd_counter_maps_clock_reset_inputs_and_outputs_and_ties_off_the_rest() {
    let p = plan_pins(&bcd(), "clk", &BTreeSet::from(["clk".to_string()])).unwrap();
    let conns: BTreeMap<_, _> = p.conns.iter().cloned().collect();
    assert_eq!(conns["clk"], "clk");
    assert_eq!(conns["rst"], "~rst_n");
    assert_eq!(conns["clear_btn"], "ui_in[0]");
    assert_eq!(conns["count"], "uo_out[3:0]");
    assert!(
        p.lines
            .iter()
            .any(|l| l.contains("inverted") && l.contains("check this")),
        "{:?}",
        p.lines
    );
    let v = wrapper("tt_um_me_bcd_counter", "bcd_counter", &p);
    for want in [
        "module tt_um_me_bcd_counter (",
        "  bcd_counter u_design (",
        "      .rst(~rst_n),",
        "  assign uo_out[7:4] = 4'd0;",
        "  assign uio_out = 8'd0;",
        "  assign uio_oe  = 8'b00000000;",
        "  wire _unused = &{ena, ui_in[7:1], uio_in, 1'b0};",
    ] {
        assert!(v.contains(want), "missing {want:?} in\n{v}");
    }
    assert_eq!(p.pinout["ui[0]"], "clear_btn");
    assert_eq!(p.pinout["uo[3]"], "count[3]");
}

#[test]
fn an_active_low_reset_goes_straight_to_rst_n() {
    let m = module(vec![
        port("clk", "input", 1),
        port("rst_n", "input", 1),
        port("q", "output", 1),
    ]);
    let p = plan_pins(&m, "clk", &BTreeSet::new()).unwrap();
    assert!(p.conns.contains(&("rst_n".into(), "rst_n".into())));
}

#[test]
fn wide_ports_spill_onto_the_bidirectional_pins_with_their_output_enables() {
    let m = module(vec![
        port("clk", "input", 1),
        port("a", "input", 10),
        port("y", "output", 12),
    ]);
    let p = plan_pins(&m, "clk", &BTreeSet::new()).unwrap();
    let conns: BTreeMap<_, _> = p.conns.iter().cloned().collect();
    assert_eq!(conns["a"], "{uio_in[1:0], ui_in[7:0]}");
    assert_eq!(conns["y"], "{uio_out[5:2], uo_out[7:0]}");
    let v = wrapper("tt_um_x", "w", &p);
    assert!(v.contains("assign uio_oe  = 8'b00111100;"), "{v}");
    assert!(v.contains("assign uio_out[1:0] = 2'd0;"), "{v}");
    assert!(v.contains("assign uio_out[7:6] = 2'd0;"), "{v}");
    assert!(v.contains("uio_in[7:2]"), "{v}");
    assert!(!v.contains("assign uo_out"), "{v}");
}

#[test]
fn too_many_pins_an_inout_and_a_second_clock_are_refused_with_the_reason() {
    let wide = module(vec![port("a", "input", 12), port("y", "output", 13)]);
    let e = plan_pins(&wide, "clk", &BTreeSet::new())
        .unwrap_err()
        .to_string();
    assert!(e.contains("12 input and 13 output bits"), "{e}");
    let io = module(vec![port("bus", "inout", 8)]);
    assert!(
        plan_pins(&io, "clk", &BTreeSet::new())
            .unwrap_err()
            .to_string()
            .contains("inout")
    );
    let two = BTreeSet::from(["clk".to_string(), "clear_btn".to_string()]);
    let e = plan_pins(&bcd(), "clk", &two).unwrap_err().to_string();
    assert!(e.contains("`clear_btn` clocks flip-flops"), "{e}");
}

#[test]
fn clock_inputs_follow_flip_flop_clocks_up_through_instances() {
    // top.clk -> u_leaf.c -> $dff.CLK; top.en goes to a data pin only.
    let netlist = json!({"modules": {
        "top": {
            "ports": {"clk": {"direction": "input", "bits": [2]}, "en": {"direction": "input", "bits": [3]}},
            "cells": {"u_leaf": {"type": "leaf", "connections": {"c": [2], "d": [3]}}}
        },
        "leaf": {
            "ports": {"c": {"direction": "input", "bits": [2]}, "d": {"direction": "input", "bits": [3]}},
            "cells": {"$1": {"type": "$adff", "connections": {"CLK": [2], "D": [3]}}}
        }
    }});
    assert_eq!(
        clock_inputs(&netlist, "top"),
        BTreeSet::from(["clk".to_string()])
    );
}

#[test]
fn only_https_github_repository_addresses_are_taken() {
    assert_eq!(
        github_owner("https://github.com/Some-One/chip.git").unwrap(),
        "some_one"
    );
    assert_eq!(github_owner("https://github.com/me/chip/").unwrap(), "me");
    for bad in [
        "git@github.com:me/chip.git",
        "https://gitlab.com/me/chip",
        "https://github.com/me",
        "https://github.com/me/chip/tree/main",
        "https://github.com/m e/x",
    ] {
        assert!(github_owner(bad).is_err(), "{bad}");
    }
}

#[test]
fn info_yaml_keeps_the_template_and_fills_its_lines() {
    let template = template_file("tt_sky130", "info.yaml").unwrap();
    let pinout = BTreeMap::from([
        ("ui[0]".to_string(), "clear_btn".to_string()),
        ("uo[0]".to_string(), "count[0]".to_string()),
    ]);
    let sources = vec![
        "tt_um_me_bcd.v".to_string(),
        "../rtl/bcd_counter.v".to_string(),
    ];
    let y = info_yaml(
        template,
        &InfoFields {
            fresh: true,
            title: "bcd_counter",
            author: "",
            clock_hz: 100_000_000,
            top_module: "tt_um_me_bcd",
            sources: &sources,
            pinout: &pinout,
        },
    );
    assert!(y.contains("top_module: \"tt_um_me_bcd\""), "{y}");
    assert!(y.contains("clock_hz: 100000000"), "{y}");
    assert!(y.contains("  - \"../rtl/bcd_counter.v\""), "{y}");
    assert!(
        !y.contains("project.v"),
        "the template's source list is replaced:\n{y}"
    );
    assert!(y.contains("ui[0]: \"clear_btn\""), "{y}");
    assert!(y.contains("ui[1]: \"\""), "{y}");
    assert!(
        y.contains("uo[7]: \"\""),
        "the template's counter names are cleared:\n{y}"
    );
    assert!(
        y.contains("author:       \"Your Name\""),
        "no git name: the template's placeholder stays\n{y}"
    );
    assert!(y.contains("yaml_version"), "{y}");
    assert!(
        !y.contains("8-bit counter"),
        "the template's description is replaced:\n{y}"
    );
}

#[test]
fn the_manifest_gets_the_wrapper_as_top_and_src_in_the_sources() {
    let t = "[project]\nname = \"b\"\ntop = \"bcd_counter\"  # the design\n\n[sources]\nrtl = [\"rtl/**/*.v\"]\n";
    let out = set_tt_top(t, "tt_um_me_bcd_counter", "src/tt_um_me_bcd_counter.v").unwrap();
    assert!(
        out.contains("top = \"tt_um_me_bcd_counter\"  # the design"),
        "{out}"
    );
    assert!(out.contains("\"src/tt_um_me_bcd_counter.v\""), "{out}");
    assert_eq!(
        set_tt_top(&out, "tt_um_me_bcd_counter", "src/tt_um_me_bcd_counter.v").unwrap(),
        out
    );
}

#[test]
fn gitignore_gets_the_run_and_tool_folders_once() {
    let once = with_ignores("runs\n*.vcd");
    assert_eq!(once, "runs\n*.vcd\ntt/\n.indie/\ntt_submission/\n");
    assert_eq!(with_ignores(&once), once);
}

#[test]
fn an_existing_info_yaml_keeps_what_the_person_wrote() {
    let mine = "project:
  title: \"My counter\"
  author: \"Me\"
  description: \"Counts\"
  clock_hz: 5
  top_module: \"tt_um_old\"
  source_files:
    - \"old.v\"
pinout:
  ui[0]: \"old\"
";
    let sources = vec!["tt_um_me_bcd.v".to_string(), "bcd_counter.v".to_string()];
    let pinout = BTreeMap::from([("ui[0]".to_string(), "en".to_string())]);
    let y = info_yaml(
        mine,
        &InfoFields {
            fresh: false,
            title: "bcd_counter",
            author: "x",
            clock_hz: 1,
            top_module: "tt_um_me_bcd",
            sources: &sources,
            pinout: &pinout,
        },
    );
    for keep in [
        "title: \"My counter\"",
        "author: \"Me\"",
        "description: \"Counts\"",
        "clock_hz: 5",
    ] {
        assert!(y.contains(keep), "{keep} in\n{y}");
    }
    assert!(
        y.contains("top_module: \"tt_um_me_bcd\"")
            && y.contains("- \"bcd_counter.v\"")
            && y.contains("ui[0]: \"en\""),
        "{y}"
    );
    assert!(!y.contains("old.v"), "{y}");
}
