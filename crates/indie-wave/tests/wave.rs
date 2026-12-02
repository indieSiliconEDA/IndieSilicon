//! Tests on small fixtures made from the counter template.
//!
//! `counter.vcd` is the `waves.vcd` that `indie new ctr && indie -C ctr sim` writes (Icarus
//! Verilog 14); `counter.fst` is `vcd2fst counter.vcd counter.fst`. Timescale 1ps; the clock
//! period is 10ns, `count` first gets a value (0) at 5ns and reaches 20 at 205ns.

use std::path::PathBuf;

use indie_wave::{Radix, SummaryOptions, Time, Value, WaveError, Waveform, Window};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

const BOTH: [&str; 2] = ["counter.vcd", "counter.fst"];

fn s(x: &str) -> String {
    x.to_string()
}

fn ns(n: u64) -> Time {
    Time::parse(&format!("{n}ns")).unwrap()
}

#[test]
fn opens_vcd_and_fst_and_reports_info() {
    for f in BOTH {
        let w = Waveform::open(fixture(f)).unwrap();
        let info = w.info();
        assert_eq!(info.timescale.as_deref(), Some("1ps"), "{f}");
        assert_eq!(
            info.format.to_string(),
            if f.ends_with("vcd") { "VCD" } else { "FST" }
        );
        assert!(info.signal_count >= 10, "{f}: {}", info.signal_count);
    }
}

#[test]
fn lists_hierarchical_signals_with_widths_and_filters() {
    for f in BOTH {
        let w = Waveform::open(fixture(f)).unwrap();
        let all = w.signals(None);
        let count = all.iter().find(|s| s.name == "tb_counter.count").unwrap();
        assert_eq!(count.width, 8, "{f}");
        assert_eq!(count.encoding, "bits");
        assert_eq!(count.range.as_deref(), Some("[7:0]"));
        let en = all.iter().find(|s| s.name == "tb_counter.en").unwrap();
        assert_eq!((en.width, en.kind.as_str()), (1, "reg"), "{f}");
        assert!(all.iter().any(|s| s.name == "tb_counter.dut.count"));

        let dut: Vec<_> = w
            .signals(Some("DUT."))
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert!(dut.contains(&s("tb_counter.dut.count")), "{dut:?}");
        assert!(
            dut.iter().all(|n| n.starts_with("tb_counter.dut.")),
            "{dut:?}"
        );
        let glob: Vec<_> = w
            .signals(Some("tb_counter.?n"))
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(glob, vec![s("tb_counter.en")], "{f}");
    }
}

#[test]
fn values_in_a_window_are_timescale_aware() {
    for f in BOTH {
        let mut w = Waveform::open(fixture(f)).unwrap();
        let r = w
            .values(&[s("tb_counter.count")], Some(ns(0)), Some(ns(50)), 100)
            .unwrap();
        let c = &r[0];
        let times: Vec<_> = c.changes.iter().map(|c| c.time.as_str()).collect();
        assert_eq!(times, ["0", "5ns", "15ns", "25ns", "35ns", "45ns"], "{f}");
        let vals: Vec<_> = c
            .changes
            .iter()
            .map(|c| c.value.format(Radix::Dec))
            .collect();
        assert_eq!(vals[1..], ["0", "1", "2", "3", "4"], "{f}");
        assert_eq!(c.changes[0].value.to_string(), "0bxxxxxxxx", "{f}");
        assert_eq!(c.changes[1].time_fs, 5_000_000);
        assert_eq!((c.total_changes, c.truncated, c.width), (6, false, 8));
        assert!(c.initial.is_none());
    }
}

#[test]
fn window_reports_the_value_before_it_and_includes_both_ends() {
    for f in BOTH {
        let mut w = Waveform::open(fixture(f)).unwrap();
        // count changes at 95ns (to 9) and 105ns (to 10).
        let r = w
            .values(&[s("tb_counter.count")], Some(ns(96)), Some(ns(105)), 10)
            .unwrap();
        assert_eq!(r[0].initial, Some(Value::Bits("00001001".into())), "{f}");
        assert_eq!(r[0].changes.len(), 1);
        assert_eq!(r[0].changes[0].time, "105ns");
        // A change exactly at `from` is a change, not the initial value.
        let r = w
            .values(&[s("tb_counter.count")], Some(ns(105)), Some(ns(105)), 10)
            .unwrap();
        assert_eq!(r[0].changes.len(), 1, "{f}");
        assert_eq!(r[0].initial, Some(Value::Bits("00001001".into())));
        // Empty window.
        let r = w
            .values(&[s("tb_counter.count")], Some(ns(106)), Some(ns(110)), 10)
            .unwrap();
        assert!(r[0].changes.is_empty());
        assert_eq!(r[0].total_changes, 0);
    }
}

#[test]
fn max_changes_caps_and_flags_truncation() {
    let mut w = Waveform::open(fixture("counter.vcd")).unwrap();
    let r = w.values(&[s("tb_counter.clk")], None, None, 5).unwrap();
    assert_eq!(r[0].changes.len(), 5);
    assert!(r[0].truncated);
    assert!(r[0].total_changes > 5);
    let r = w.values(&[s("tb_counter.clk")], None, None, 0).unwrap();
    assert_eq!(r[0].changes.len(), r[0].total_changes);
    assert!(!r[0].truncated);
}

#[test]
fn value_at_returns_the_last_change_at_or_before() {
    for f in BOTH {
        let mut w = Waveform::open(fixture(f)).unwrap();
        let at = |w: &mut Waveform, sig: &str, t: Time| w.value_at(sig, t).unwrap();
        assert_eq!(
            at(&mut w, "tb_counter.count", ns(4))
                .unwrap()
                .format(Radix::Auto),
            "0bxxxxxxxx"
        );
        assert_eq!(
            at(&mut w, "tb_counter.count", ns(5))
                .unwrap()
                .format(Radix::Dec),
            "0"
        );
        assert_eq!(
            at(&mut w, "tb_counter.count", ns(30))
                .unwrap()
                .format(Radix::Dec),
            "2",
            "{f}"
        );
        assert_eq!(
            at(&mut w, "tb_counter.count", ns(10_000))
                .unwrap()
                .format(Radix::Dec),
            "20"
        );
        assert_eq!(at(&mut w, "tb_counter.en", ns(5)).unwrap().to_string(), "0");
        assert_eq!(at(&mut w, "tb_counter.en", ns(6)).unwrap().to_string(), "1");
        assert_eq!(
            at(&mut w, "tb_counter.en", ns(206)).unwrap().to_string(),
            "0"
        );
    }
}

#[test]
fn vcd_and_fst_agree_on_every_signal() {
    let mut a = Waveform::open(fixture("counter.vcd")).unwrap();
    let mut b = Waveform::open(fixture("counter.fst")).unwrap();
    let names: Vec<String> = a.signals(None).into_iter().map(|s| s.name).collect();
    let mut nb: Vec<String> = b.signals(None).into_iter().map(|s| s.name).collect();
    nb.sort();
    let mut na = names.clone();
    na.sort();
    assert_eq!(na, nb);
    let ra = a.values(&names, None, None, 0).unwrap();
    let rb = b.values(&names, None, None, 0).unwrap();
    // vcd2fst drops the value Icarus dumps for the `WIDTH` parameter; compare real signals.
    for x in ra.iter().filter(|x| !x.name.ends_with(".WIDTH")) {
        let y = rb.iter().find(|y| y.name == x.name).unwrap();
        assert_eq!(x.changes, y.changes, "{}", x.name);
    }
    assert_eq!(a.time_range().unwrap(), b.time_range().unwrap());
    assert_eq!(a.time_range().unwrap(), Some((Time::ZERO, ns(216))));
}

#[test]
fn glob_names_expand() {
    let mut w = Waveform::open(fixture("counter.vcd")).unwrap();
    let r = w.values(&[s("tb_counter.dut.*")], None, None, 1).unwrap();
    let names: Vec<_> = r.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"tb_counter.dut.count"), "{names:?}");
    assert!(names.iter().all(|n| n.starts_with("tb_counter.dut.")));
}

#[test]
fn bare_numbers_are_ticks_of_the_files_timescale() {
    let w = Waveform::open(fixture("counter.vcd")).unwrap();
    assert_eq!(w.parse_time("5000").unwrap(), ns(5));
    assert_eq!(w.parse_time("5ns").unwrap(), ns(5));
    assert!(w.parse_time("fast").is_err());
}

#[test]
fn bad_input_gives_clear_errors() {
    let mut w = Waveform::open(fixture("counter.vcd")).unwrap();
    let e = w.values(&[s("tb_counter.cnt")], None, None, 1).unwrap_err();
    assert!(matches!(e, WaveError::NoSuchSignal { .. }));
    let e = w
        .values(&[s("tb_counter.coun")], None, None, 1)
        .unwrap_err()
        .to_string();
    assert!(e.contains("no signal named"), "{e}");
    let e = w
        .value_at("nope.count", Time::ZERO)
        .unwrap_err()
        .to_string();
    assert!(e.contains("count") || e.contains("list signals"), "{e}");

    let e = Waveform::open(fixture("missing.vcd"))
        .err()
        .unwrap()
        .to_string();
    assert!(e.contains("missing.vcd"), "{e}");
    let tmp = tempfile::tempdir().unwrap();
    let junk = tmp.path().join("junk.vcd");
    std::fs::write(&junk, "this is not a waveform\n").unwrap();
    assert!(Waveform::open(&junk).is_err());
}

#[test]
fn summary_is_a_compact_table_of_changes() {
    let mut w = Waveform::open(fixture("counter.vcd")).unwrap();
    let text = w
        .summarize(
            &[s("tb_counter.count"), s("tb_counter.en")],
            Window {
                from: Some(ns(0)),
                to: Some(ns(50)),
            },
            &SummaryOptions {
                max_rows: 40,
                radix: Radix::Dec,
            },
        )
        .unwrap();
    println!("{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("counter.vcd (VCD, timescale 1ps), window 0..50ns, 2 signal(s)"));
    assert!(lines[1].starts_with("time"));
    assert!(lines[1].contains("tb_counter.count") && lines[1].contains("tb_counter.en"));
    // en changes at 0 (to 0) and 6ns (to 1); count changes at 0, 5, 15, ... 45ns.
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("6ns") && l.trim_end().ends_with('1'))
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("25ns") && l.contains('2'))
    );
    assert!(!text.contains("TRUNCATED"), "{text}");
}

#[test]
fn summary_is_capped_with_an_explicit_notice() {
    let mut w = Waveform::open(fixture("counter.vcd")).unwrap();
    let text = w
        .summarize(
            &[s("tb_counter.clk"), s("tb_counter.count")],
            Window::default(),
            &SummaryOptions {
                max_rows: 6,
                radix: Radix::Auto,
            },
        )
        .unwrap();
    println!("{text}");
    assert!(text.contains("[TRUNCATED: showing the first"), "{text}");
    assert!(text.contains("Narrow --from/--to"));
    // title + header + 6 rows + legend + notice
    assert!(text.lines().count() <= 10, "{text}");
}

#[test]
fn summary_of_an_empty_window_says_so() {
    let mut w = Waveform::open(fixture("counter.vcd")).unwrap();
    let text = w
        .summarize(
            &[s("tb_counter.count")],
            Window {
                from: Some(ns(500)),
                to: Some(ns(600)),
            },
            &SummaryOptions::default(),
        )
        .unwrap();
    // The value held since 205ns is shown as `before`; nothing changes inside the window.
    assert!(text.contains("before"), "{text}");
    assert!(!text.contains("TRUNCATED"));
}

#[test]
fn json_shape_is_stable() {
    let mut w = Waveform::open(fixture("counter.vcd")).unwrap();
    let r = w
        .values(&[s("tb_counter.en")], Some(ns(0)), Some(ns(10)), 10)
        .unwrap();
    let v = serde_json::to_value(&r[0]).unwrap();
    assert_eq!(v["name"], "tb_counter.en");
    assert_eq!(v["width"], 1);
    assert_eq!(v["changes"][0]["time_fs"], 0);
    assert_eq!(v["changes"][1]["time"], "6ns");
    assert_eq!(v["changes"][1]["value"], "1");
    assert_eq!(v["truncated"], false);
}

/// Writes a ~100 MB VCD (many signals, many changes) and checks that listing is instant and a
/// one-signal query works. Run: `cargo test -p indie-wave --release -- --ignored --nocapture`.
#[test]
#[ignore = "writes a 100 MB file; run manually"]
fn large_vcd_opens_lazily() {
    use std::io::Write;
    use std::time::Instant;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("big.vcd");
    {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        writeln!(f, "$timescale 1ns $end\n$scope module top $end").unwrap();
        let n = 200;
        for i in 0..n {
            writeln!(f, "$var wire 16 s{i} sig{i} [15:0] $end").unwrap();
        }
        writeln!(f, "$upscope $end\n$enddefinitions $end").unwrap();
        let mut t = 0u64;
        while std::fs::metadata(&path).map_or(0, |m| m.len()) < 100_000_000 {
            for _ in 0..20_000 {
                t += 1;
                writeln!(f, "#{t}").unwrap();
                for i in 0..4 {
                    let sig = (t as usize * 7 + i * 13) % n;
                    writeln!(f, "b{:b} s{sig}", t & 0xffff).unwrap();
                }
            }
            f.flush().unwrap();
        }
    }
    let size = std::fs::metadata(&path).unwrap().len();
    let t0 = Instant::now();
    let mut w = Waveform::open(&path).unwrap();
    println!(
        "open (header only): {:?} for {} MB",
        t0.elapsed(),
        size / 1_000_000
    );
    assert_eq!(w.signals(None).len(), 200);
    let t1 = Instant::now();
    let r = w
        .values(&[s("top.sig3")], Some(Time::parse("1us").unwrap()), None, 5)
        .unwrap();
    println!("first query (reads body): {:?}", t1.elapsed());
    assert_eq!(r[0].changes.len(), 5);
    let t2 = Instant::now();
    w.values(&[s("top.sig4")], None, None, 5).unwrap();
    println!("second signal: {:?}", t2.elapsed());
}
