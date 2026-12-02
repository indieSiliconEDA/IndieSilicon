use super::*;

/// Captured from `openroad` on the golden `spm` run (sky130A), first lines plus an escaped name.
const DUMP: &str = "\
OpenROAD 26Q4 banner line that is not an instance
INST _128_ sky130_fd_sc_hd__buf_6 27140 57120 31280 59840 R180 1000
INST _129_ sky130_fd_sc_hd__nand2_1 34500 78880 35880 81600 MX 1000
INST _130_ sky130_fd_sc_hd__nor2_1 13340 48960 14720 51680 R0 1000
INST dsa[12].x sky130_fd_sc_hd__dfxtp_1 1000 2000 3000 4000 R0 1000
INST broken line
";

fn idx() -> InstanceIndex {
    parse_dump(DUMP)
}

#[test]
fn parses_instance_lines_in_microns_and_skips_the_rest() {
    let i = idx();
    assert_eq!(i.instances.len(), 4);
    assert_eq!(i.instances[0].bbox, [27.14, 57.12, 31.28, 59.84]);
    assert_eq!(i.instances[1].orient, "MX");
}

#[test]
fn stage_pins_map_to_boxes_with_escaping_and_ports_handled() {
    let names: Vec<String> = ["clk", "_128_/A", "_128_/X", "dsa\\[12\\].x/CLK", "ghost/Z"]
        .map(String::from)
        .to_vec();
    let (boxes, missing) = idx().boxes_for(&names);
    let got: Vec<&str> = boxes.iter().map(|b| b.instance.as_str()).collect();
    assert_eq!(got, ["_128_", "dsa[12].x"], "repeats are dropped");
    assert_eq!(missing, ["clk", "ghost/Z"]);
}

#[test]
fn a_point_finds_the_instance_under_it() {
    let i = idx();
    assert_eq!(i.at(30.0, 58.0).unwrap().name, "_128_");
    assert!(i.at(0.0, 0.0).is_none());
}

#[test]
fn source_comes_from_the_netlist_attribute_when_there_is_one() {
    let d = tempfile::tempdir().unwrap();
    let json = d.path().join("t.h.json");
    std::fs::write(
        &json,
        r#"{"modules":{"top":{"cells":{
            "u1":{"type":"$and","attributes":{"src":"rtl/a.v:7.3-7.9"}},
            "_5_":{"type":"sky130","attributes":{}}}}}}"#,
    )
    .unwrap();
    let files = RunFiles {
        run_dir: d.path().into(),
        gds: "x.gds".into(),
        odb: None,
        lyrdb: None,
        netlist_json: Some(json),
        render: None,
    };
    assert_eq!(source_of(&files, "u1").as_deref(), Some("rtl/a.v:7.3-7.9"));
    assert_eq!(source_of(&files, "_5_"), None);
    assert_eq!(source_of(&files, "nope"), None);
}
