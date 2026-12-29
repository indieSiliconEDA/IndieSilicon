"""Tests for the shim with LibreLane mocked (tests/fake_librelane.py)."""

import io
import json
import logging
import os
import subprocess
import sys
from decimal import Decimal

import pytest

HERE = os.path.dirname(os.path.abspath(__file__))
SHIM_ROOT = os.path.dirname(HERE)
sys.path.insert(0, SHIM_ROOT)
sys.path.insert(0, HERE)

import fake_librelane as fl  # noqa: E402
from indie_shim import librelane_runner as lr  # noqa: E402
from indie_shim.env import prepare_environment  # noqa: E402
from indie_shim.events import EventWriter, jsonable  # noqa: E402


@pytest.fixture(autouse=True)
def clean_logger():
    yield
    logger = logging.getLogger("__librelane__")
    for h in list(logger.handlers):
        logger.removeHandler(h)


def steps_ok():
    return [
        fl.make_step("Yosys.Synthesis", "Synthesis", {"nl": "/w/a.nl.v"}, {"design__instance__area": 10.5}),
        fl.make_step("OpenROAD.Floorplan", "Floorplan", {"odb": "/w/a.odb"}, {"design__die__area": 1000}),
        fl.make_step("OpenROAD.CTS", "CTS", {"def": "/w/a.def"}, {"clock__skew__worst_setup": Decimal("0.25")}),
        fl.make_step("OpenROAD.STAMidPNR-1", "STA", None, {"timing__setup__ws": -0.5}),
    ]


def base_request(tmp_path, tag="T1"):
    run_dir = tmp_path / "runs" / "flow" / tag
    run_dir.mkdir(parents=True, exist_ok=True)
    return {
        "version": 1,
        "config": str(tmp_path / "config.json"),
        "design_dir": str(tmp_path),
        "pdk": "sky130A",
        "pdk_root": "/pdks",
        "std_cell_lib": "sky130_fd_sc_hd",
        "run_dir": str(run_dir),
    }


def run_request(tmp_path, steps, extra=None, gating=None, init_error=None):
    flow = fl.install(steps, gating=gating, init_error=init_error)
    raw = {**base_request(tmp_path), **(extra or {})}
    out = io.StringIO()
    code = lr.run(lr.Request(raw), EventWriter(out))
    events = [json.loads(line) for line in out.getvalue().splitlines()]
    return code, events, flow, raw["run_dir"]


def finished(events):
    return {e["id"]: e for e in events if e["event"] == "step_finished"}


def test_full_run_event_order_metrics_and_artifacts(tmp_path):
    code, ev, flow, _run_dir = run_request(tmp_path, steps_ok())
    assert code == 0
    assert ev[0]["event"] == "flow_started"
    assert [s["id"] for s in ev[0]["steps"]] == [
        "Yosys.Synthesis",
        "OpenROAD.Floorplan",
        "OpenROAD.CTS",
        "OpenROAD.STAMidPNR-1",
    ]
    assert ev[-1] == {"event": "flow_finished", "ok": True, "cancelled": False, "summary": "flow complete"}
    # exactly one step is open at a time, and everything else belongs to it
    open_step = None
    for e in ev:
        if e["event"] == "step_started":
            assert open_step is None
            open_step = e["id"]
        elif e["event"] == "step_finished":
            if e["state"] != "skipped":
                assert open_step == e["id"]
            open_step = None
        elif e["event"] in ("step_log", "artifact", "diagnostic") and e["id"]:
            assert open_step == e["id"]
    done = finished(ev)
    assert [done[i]["state"] for i in done] == ["ok"] * 4
    # metrics are LibreLane's own names, only what changed, Decimals as numbers
    assert done["Yosys.Synthesis"]["metrics"] == {"extra": {"design__instance__area": 10.5}}
    assert done["OpenROAD.CTS"]["metrics"] == {"extra": {"clock__skew__worst_setup": 0.25}}
    arts = [(e["kind"], e["path"]) for e in ev if e["event"] == "artifact"]
    assert ("netlist", "/w/a.nl.v") in arts
    assert ("odb", "/w/a.odb") in arts
    assert ("def", "/w/a.def") in arts
    assert any(k == "log" for k, _ in arts)
    # the flow gets the PDK from the request and the run directory through the public tag API
    init = flow.calls[0]
    assert init[2:] == ("sky130A", "/pdks", "sky130_fd_sc_hd", str(tmp_path))
    assert flow.calls[1][1] == "flow/T1"


def test_optional_steps_come_from_gating_variables():
    flow = fl.install(steps_ok(), gating={"OpenROAD.CTS": ["RUN_CTS"], "OpenROAD.STAMid*": ["X"]})
    described = {s["id"]: s for s in lr.describe_steps(flow)}
    assert described["OpenROAD.CTS"]["optional"] is True
    assert described["OpenROAD.STAMidPNR-1"]["optional"] is True
    assert described["Yosys.Synthesis"]["optional"] is False
    assert described["Yosys.Synthesis"]["description"] == "Synthesis."
    assert described["Yosys.Synthesis"]["name"] == "Synthesis"


def test_skipped_steps_are_reported_before_the_next_step_and_at_the_end(tmp_path):
    extra = {"to": "OpenROAD.Floorplan", "skip": ["OpenROAD.CTS"]}
    code, ev, _flow, _ = run_request(tmp_path, steps_ok(), extra)
    assert code == 0
    done = finished(ev)
    assert done["Yosys.Synthesis"]["state"] == "ok"
    assert done["OpenROAD.CTS"]["state"] == "skipped"
    assert done["OpenROAD.STAMidPNR-1"]["state"] == "skipped"
    assert len(done) == 4
    assert not [e for e in ev if e["event"] == "step_started" and e["id"] == "OpenROAD.CTS"]


def test_from_step_resumes_with_the_state_of_the_previous_step(tmp_path):
    code, _ev, _flow, prev = run_request(tmp_path, steps_ok())
    assert code == 0
    flow = fl.install(steps_ok())
    raw = {**base_request(tmp_path, "T2"), "from": "OpenROAD.CTS", "resume_from": prev}
    out = io.StringIO()
    assert lr.run(lr.Request(raw), EventWriter(out)) == 0
    ev = [json.loads(line) for line in out.getvalue().splitlines()]
    done = finished(ev)
    assert done["Yosys.Synthesis"]["state"] == "skipped"
    assert done["OpenROAD.Floorplan"]["state"] == "skipped"
    assert done["OpenROAD.CTS"]["state"] == "ok"
    started = [e["id"] for e in ev if e["event"] == "step_started"]
    assert started == ["OpenROAD.CTS", "OpenROAD.STAMidPNR-1"]
    initial = [c for c in flow.calls if c[0] == "start"][0][5]
    # the state after Floorplan: it has the odb and the Floorplan metrics, but not CTS's
    assert initial["odb"] == "/w/a.odb"
    assert "clock__skew__worst_setup" not in initial.metrics
    # only CTS onward has a step directory in the new run
    assert sorted(os.listdir(raw["run_dir"])) == ["01-openroad-cts", "02-openroad-stamidpnr-1"]


def test_from_step_without_a_usable_earlier_run_is_an_error(tmp_path):
    fl.install(steps_ok())
    empty = tmp_path / "empty"
    empty.mkdir()
    base = base_request(tmp_path, "T9")
    with pytest.raises(lr.ShimError, match="needs an earlier run"):
        lr.run(lr.Request({**base, "from": "OpenROAD.CTS"}), EventWriter(io.StringIO()))
    with pytest.raises(lr.ShimError, match="no results for any step before"):
        raw = {**base, "from": "OpenROAD.CTS", "resume_from": str(empty)}
        lr.run(lr.Request(raw), EventWriter(io.StringIO()))


@pytest.mark.parametrize("restart,setting", [
    ("OpenROAD.RepairDesignPostGRT", "RUN_POST_GRT_DESIGN_REPAIR"),
    ("OpenROAD.ResizerTimingPostGRT", "RUN_POST_GRT_RESIZER_TIMING"),
])
def test_audited_restart_reuses_only_matching_checkpoint(tmp_path, monkeypatch, restart, setting):
    steps = [fl.make_step("Yosys.Synthesis", "Synthesis"), fl.make_step(restart, "Repair")]
    _, _, _, parent = run_request(tmp_path, steps)
    parent_config = os.path.join(parent, "config.json")
    with open(parent_config, "w", encoding="utf-8") as file:
        json.dump({"CLOCK_PERIOD": 10, setting: False}, file)
    with open(os.path.join(parent, "checkpoint-proof.json"), "w", encoding="utf-8") as file:
        json.dump({restart: {"state": "original"}}, file)
    monkeypatch.setattr(lr, "checkpoint_proof", lambda req, ids, prev, target: {"state": "original"})

    def rerun(tag, clock):
        raw = base_request(tmp_path, tag)
        raw.update({"from": restart, "resume_from": parent, "audit_checkpoint": True})
        with open(raw["config"], "w", encoding="utf-8") as file:
            json.dump({"CLOCK_PERIOD": clock, setting: True}, file)
        _, events, _, directory = run_request(tmp_path, steps, raw)
        result = lr.read_json(os.path.join(directory, "checkpoint-result.json"))
        return [e["id"] for e in events if e["event"] == "step_started"], result

    ran, result = rerun("valid", 10)
    assert ran == [restart]
    assert result["reused"]

    ran, result = rerun("upstream-changed", 20)
    assert ran == ["Yosys.Synthesis", restart]
    assert not result["reused"]

    monkeypatch.setattr(lr, "checkpoint_proof", lambda req, ids, prev, target: {"state": "changed"})
    ran, result = rerun("tampered", 10)
    assert ran == ["Yosys.Synthesis", restart]
    assert not result["reused"]


def test_recipe_refuses_a_plugin_changed_after_approval(tmp_path):
    plugin = tmp_path / "custom.py"
    plugin.write_text("raise AssertionError('unapproved bytes ran')", encoding="utf-8")
    fl.install(steps_ok())
    raw = base_request(tmp_path)
    raw["recipe"] = {"plugin": {"path": str(plugin), "sha256": "0" * 64}}
    with pytest.raises(lr.ShimError, match="plugin changed after approval"):
        lr.run(lr.Request(raw), EventWriter(io.StringIO()))


def test_recipe_normalizes_legacy_boolean_values_only(tmp_path):
    from types import SimpleNamespace

    raw = base_request(tmp_path)
    raw["recipe"] = {}
    with open(raw["config"], "w", encoding="utf-8") as file:
        json.dump({"RUN_CTS": 1, "INTEGER": 0, "BAD_BOOL": 2}, file)
    flow = SimpleNamespace(get_all_config_variables=lambda: [
        SimpleNamespace(name="RUN_CTS", type=bool),
        SimpleNamespace(name="INTEGER", type=int),
        SimpleNamespace(name="BAD_BOOL", type=bool),
    ])
    config = lr.read_json(lr.recipe_config(lr.Request(raw), flow))
    assert config["RUN_CTS"] is True
    assert type(config["INTEGER"]) is int and config["INTEGER"] == 0
    assert config["BAD_BOOL"] == 2

def test_unknown_step_ids_are_rejected(tmp_path):
    fl.install(steps_ok())
    base = base_request(tmp_path)
    for field in ("from", "to"):
        with pytest.raises(lr.ShimError, match="no step 'Nope'"):
            lr.run(lr.Request({**base, field: "Nope"}), EventWriter(io.StringIO()))
    with pytest.raises(lr.ShimError, match="no step 'Nope'"):
        lr.run(lr.Request({**base, "skip": ["Nope"]}), EventWriter(io.StringIO()))


def test_a_failing_step_is_identified_with_a_log_excerpt(tmp_path):
    steps = steps_ok()
    steps[2] = fl.make_step("OpenROAD.CTS", "CTS", fail=fl.StepError("CTS: subprocess failed"))
    code, ev, _f, _ = run_request(tmp_path, steps)
    assert code == 0  # the design failed, the shim did not
    done = finished(ev)
    assert done["OpenROAD.CTS"]["state"] == "fail"
    assert done["OpenROAD.STAMidPNR-1"]["state"] == "skipped"
    diags = [e["diagnostic"] for e in ev if e["event"] == "diagnostic" and e["id"] == "OpenROAD.CTS"]
    assert len(diags) == 1 and diags[0]["severity"] == "error"
    assert "CTS: subprocess failed" in diags[0]["message"]
    assert "boom here" in diags[0]["message"]  # the log excerpt
    assert diags[0]["file"].endswith("openroad-cts.log")
    assert ev[-1]["ok"] is False and "OpenROAD.CTS" in ev[-1]["summary"]


def test_deferred_errors_fail_the_step_but_the_flow_continues(tmp_path):
    steps = steps_ok()
    steps[1] = fl.make_step("Checker.Timing", "Timing", fail=fl.DeferredStepError("setup violations"))
    _code, ev, _f, _ = run_request(tmp_path, steps)
    done = finished(ev)
    assert done["Checker.Timing"]["state"] == "fail"
    assert done["OpenROAD.CTS"]["state"] == "ok"  # still ran
    assert ev[-1]["ok"] is False
    msg = [e["diagnostic"]["message"] for e in ev if e["event"] == "diagnostic"][0]
    assert "deferred" in msg


def test_logging_becomes_step_logs_and_diagnostics(tmp_path):
    steps = steps_ok()
    steps[0] = fl.make_step(
        "Yosys.Synthesis",
        "Synthesis",
        None,
        None,
        log_lines=[
            ("SUBPROCESS", "[WARNING STA-1212] something odd"),
            ("SUBPROCESS", "[ERROR ORD-0001] bad"),
            ("SUBPROCESS", "plain text"),
            ("SUBPROCESS", "%Warning-WIDTH: /w/rtl/a.v:12:5: Operator ADD expects 8 bits"),
            ("WARNING", "LibreLane says careful"),
            ("WARNING", "[STA-1171] a tool warning that LibreLane re-logged"),
        ],
    )
    _code, ev, _f, _ = run_request(tmp_path, steps)
    logs = [e["line"] for e in ev if e["event"] == "step_log"]
    assert logs[:3] == ["[WARNING STA-1212] something odd", "[ERROR ORD-0001] bad", "plain text"]
    assert len(logs) == 6
    diags = [e["diagnostic"] for e in ev if e["event"] == "diagnostic"]
    assert [(d["severity"], d["tool"]) for d in diags] == [
        ("warning", "yosys"),
        ("error", "yosys"),
        ("warning", "verilator"),
        ("warning", "librelane"),
        ("warning", "yosys"),
    ]
    assert diags[0]["code"] == "STA-1212"
    assert diags[2]["file"] == "/w/rtl/a.v" and diags[2]["line"] == 12 and diags[2]["column"] == 5
    assert diags[4]["code"] == "STA-1171"
    assert finished(ev)["Yosys.Synthesis"]["state"] == "warn"  # LibreLane's own warning


def test_tool_coded_warnings_alone_do_not_make_a_step_warn(tmp_path):
    steps = steps_ok()
    steps[0] = fl.make_step(
        "Yosys.Synthesis", "Synthesis", None, None, log_lines=[("WARNING", "[STA-1171] noisy pad library")]
    )
    _code, ev, _f, _ = run_request(tmp_path, steps)
    assert finished(ev)["Yosys.Synthesis"]["state"] == "ok"


def test_tool_diagnostics_are_capped_per_step(tmp_path):
    lines = [("SUBPROCESS", f"[WARNING XX-{i:04d}] w{i}") for i in range(lr.MAX_TOOL_DIAGNOSTICS_PER_STEP + 30)]
    steps = steps_ok()
    steps[0] = fl.make_step("Yosys.Synthesis", "Synthesis", None, None, log_lines=lines)
    _c, ev, _f, _ = run_request(tmp_path, steps)
    assert len([e for e in ev if e["event"] == "diagnostic"]) == lr.MAX_TOOL_DIAGNOSTICS_PER_STEP
    assert len([e for e in ev if e["event"] == "step_log"]) == len(lines)  # logs are not capped


def test_invalid_configuration_is_a_failed_flow_with_a_diagnostic(tmp_path):
    code, ev, _f, _ = run_request(tmp_path, steps_ok(), init_error=ValueError("PDK 'nope' not found"))
    assert code == 0
    assert ev[0]["event"] == "flow_started"
    assert ev[-1]["ok"] is False and "rejected the configuration" in ev[-1]["summary"]
    diag = [e for e in ev if e["event"] == "diagnostic"][0]["diagnostic"]
    assert "PDK 'nope' not found" in diag["message"]
    assert all(e["state"] == "skipped" for e in ev if e["event"] == "step_finished")


def test_missing_librelane_is_a_shim_error_with_advice(monkeypatch):
    for key in [k for k in sys.modules if k == "librelane" or k.startswith("librelane.")]:
        monkeypatch.delitem(sys.modules, key)
    monkeypatch.setitem(sys.modules, "librelane", None)  # `import librelane` now raises ImportError
    with pytest.raises(lr.ShimError, match="LibreLane is not installed"):
        lr.import_librelane()


def test_request_validation(tmp_path):
    with pytest.raises(lr.ShimError, match="lacks 'pdk'"):
        lr.Request({"config": "c", "design_dir": "d", "pdk_root": "r", "run_dir": "x"})
    with pytest.raises(lr.ShimError, match="version 7"):
        lr.Request({"version": 7})
    p = tmp_path / "bad.json"
    p.write_text("[1]")
    with pytest.raises(lr.ShimError, match="not a JSON object"):
        lr.load_request(str(p))


def test_event_writer_claims_stdout_so_stray_prints_do_not_corrupt_the_stream():
    script = (
        "import sys\n"
        f"sys.path.insert(0, {SHIM_ROOT!r})\n"
        "from indie_shim.events import EventWriter\n"
        "w = EventWriter.claim_stdout()\n"
        "print('stray print')\n"
        "w.step_started('a')\n"
    )
    out = subprocess.run([sys.executable, "-c", script], capture_output=True, text=True, check=True)
    assert out.stdout.strip() == '{"event":"step_started","id":"a"}'
    assert "stray print" in out.stderr


def test_environment_adds_tool_dirs_and_never_touches_pdk_root(tmp_path):
    tools = tmp_path / "tools"
    for sub in ("bin", "openroad-librelane/bin", "yosys/bin", "klayout", "sak"):
        (tools / sub).mkdir(parents=True)
    (tools / "openroad-librelane/bin/openroad").write_text("")
    env = {"PATH": "/usr/bin", "TOOLS": str(tools), "HOME": str(tmp_path)}
    assert prepare_environment(env) is True
    parts = [os.path.normpath(p) for p in env["PATH"].split(os.pathsep)]
    assert parts[0] == os.path.normpath(str(tools / "openroad-librelane" / "bin"))
    assert parts.index(os.path.normpath(str(tools / "bin"))) < parts.index(os.path.normpath("/usr/bin"))
    assert env["_LLN_OVERRIDE_OPENROAD"].endswith("openroad-librelane/bin/openroad")
    assert "PDK_ROOT" not in env
    before = dict(env)
    prepare_environment(env)  # idempotent
    assert env == before
    assert prepare_environment({"TOOLS": str(tmp_path / "missing")}) is False


def test_jsonable_and_slugify():
    assert jsonable(Decimal("3")) == 3 and isinstance(lr.jsonable(Decimal("3")), int)
    assert jsonable(Decimal("0.5")) == 0.5
    assert jsonable({"a": [Decimal("1.5"), None, "x"]}) == {"a": [1.5, None, "x"]}
    assert lr.slugify("OpenROAD.STAMidPNR-1") == "openroad-stamidpnr-1"


def test_composite_steps_do_not_leak_their_parts_as_flow_steps(tmp_path):
    parts = [
        fl.make_step("OpenROAD.DiodeInsertion", "Diodes", {"odb": "/w/d.odb"}, {"x__y": 1}),
        fl.make_step("OpenROAD.CheckAntennas", "Check", None, {"antenna__violating__nets": 0}),
    ]
    steps = steps_ok()
    steps.insert(2, fl.make_step("OpenROAD.RepairAntennas", "Repair", children=parts))
    _code, ev, _f, _ = run_request(tmp_path, steps)
    started = [e["id"] for e in ev if e["event"] == "step_started"]
    assert started == [
        "Yosys.Synthesis",
        "OpenROAD.Floorplan",
        "OpenROAD.RepairAntennas",
        "OpenROAD.CTS",
        "OpenROAD.STAMidPNR-1",
    ]
    done = finished(ev)
    assert len(done) == 5 and all(d["state"] == "ok" for d in done.values())
    # what the parts changed shows up on the composite, which is what the flow sees
    assert done["OpenROAD.RepairAntennas"]["metrics"]["extra"] == {"x__y": 1, "antenna__violating__nets": 0}
    assert ("odb", "/w/d.odb") in [(e["kind"], e["path"]) for e in ev if e["event"] == "artifact"]


def test_non_finite_metrics_never_reach_the_wire_as_bare_tokens(tmp_path):
    steps = steps_ok()
    steps[0] = fl.make_step("Yosys.Synthesis", "Synthesis", None, {"timing__setup_r2r__ws": float("inf"), "a": float("nan")})
    out = io.StringIO()
    flow = fl.install(steps)
    del flow
    raw = base_request(tmp_path)
    lr.run(lr.Request(raw), EventWriter(out))
    text = out.getvalue()
    assert "Infinity" not in text and "NaN" not in text
    first = [json.loads(line) for line in text.splitlines() if '"step_finished"' in line][0]
    assert first["metrics"]["extra"] == {"timing__setup_r2r__ws": "inf", "a": "nan"}
    # the writer also repairs a stray non-finite number in any event
    sink = io.StringIO()
    EventWriter(sink).emit({"event": "x", "v": float("inf")})
    assert json.loads(sink.getvalue()) == {"event": "x", "v": "inf"}


def test_report_kinds_follow_the_real_file_names():
    k = lr.report_kind
    assert k("OpenROAD.STAPostPNR", "summary.rpt") == "report_sta"
    assert k("OpenROAD.STAPostPNR", "nom_tt_025C_1v80/max.rpt") == "report_sta"
    assert k("OpenROAD.STAPostPNR", "nom_tt_025C_1v80/power.rpt") == "report_power"
    assert k("OpenROAD.STAMidPNR-1", "nom_tt_025C_1v80/power.rpt") is None
    assert k("OpenROAD.STAPostPNR", "nom_tt_025C_1v80/wns.max.rpt") is None
    assert k("OpenROAD.CheckAntennas", "reports/antenna_summary.rpt") == "report_antenna"
    assert k("Magic.DRC", "reports/drc.magic.rpt") == "report_drc"
    assert k("KLayout.DRC", "reports/drc.klayout.json") == "report_drc"
    assert k("Netgen.LVS", "reports/lvs.netgen.rpt") == "report_lvs"
    assert k("OpenROAD.IRDropReport", "irdrop.rpt") == "report_ir"
    assert k("Misc.ReportManufacturability", "manufacturability.rpt") == "report_manufacturability"
    assert k("Yosys.Synthesis", "reports/stat.rpt") == "report_synth"
    assert k("OpenROAD.CTS", "or_metrics_out.json") is None


def test_a_failing_step_without_its_own_log_quotes_the_run_error_log(tmp_path):
    steps = steps_ok()
    # a checker starts no process and writes no <step>.log, but LibreLane logs to <run>/error.log
    checker = fl.make_step("Checker.SetupViolations", "Setup", fail=fl.DeferredStepError("1 setup violation"))
    checker.writes_log = False
    steps.insert(1, checker)
    fl.install(steps)
    raw = base_request(tmp_path)
    (tmp_path / "runs" / "flow" / "T1" / "error.log").write_text("noise" + chr(10) + "Setup violations: wns -3.2" + chr(10))
    out = io.StringIO()
    lr.run(lr.Request(raw), EventWriter(out))
    ev = [json.loads(line) for line in out.getvalue().splitlines()]
    d = [e["diagnostic"] for e in ev if e["event"] == "diagnostic" and e["id"] == "Checker.SetupViolations"][0]
    assert "Setup violations: wns -3.2" in d["message"]
    assert d["file"].endswith("error.log")


# ---- small designs: a utilisation-sized core too narrow for the power grid (PDN-0185) ----

SKY130 = {
    "FP_SIZING": "relative",
    "FP_CORE_UTIL": Decimal(50),
    "FP_ASPECT_RATIO": Decimal(1),
    "PDN_VOFFSET": Decimal("16.32"),
    "PDN_VWIDTH": Decimal("1.6"),
    "PDN_VSPACING": Decimal("1.7"),
    "PDN_HOFFSET": Decimal("16.65"),
    "PDN_HWIDTH": Decimal("1.6"),
    "PDN_HSPACING": Decimal("1.7"),
}


def test_a_tiny_design_gets_a_core_the_power_grid_fits_in():
    # The real failure: edgedetect, 6 cells, 85.08 um2 at 50 % -> a 13 um core; PDN-0185.
    new, message = lr.small_design_util(SKY130, {"design__instance__area": 85.0816})
    assert 0 < new < 50
    need = lr.pdn_min_core_um(SKY130)
    assert round(need, 2) == 38.20
    side = (85.0816 / (new / 100)) ** 0.5
    assert side >= need * lr.CORE_SLACK - 1e-9
    assert "FP_CORE_UTIL" in message and "DIE_AREA" in message


def test_a_design_big_enough_or_sized_by_hand_is_left_alone():
    assert lr.small_design_util(SKY130, {"design__instance__area": 5000}) is None  # 100 um core
    assert lr.small_design_util({**SKY130, "FP_SIZING": "absolute"}, {"design__instance__area": 85}) is None
    assert lr.small_design_util({**SKY130, "PDN_CFG": "my_pdn.tcl"}, {"design__instance__area": 85}) is None
    assert lr.small_design_util(SKY130, {}) is None
    assert lr.small_design_util({"FP_CORE_UTIL": 50}, {"design__instance__area": 85}) is None  # no grid known


def test_a_tall_core_is_sized_by_its_narrow_side():
    cfg = {**SKY130, "FP_ASPECT_RATIO": Decimal(4)}  # height = 4 x width
    new, _ = lr.small_design_util(cfg, {"design__instance__area": 400})
    core = 400 / (new / 100)
    width = (core / 4) ** 0.5
    assert width >= lr.pdn_min_core_um(cfg) * lr.CORE_SLACK - 1e-9


def test_the_floorplan_step_runs_with_the_lower_utilisation_and_warns():
    seen = {}

    class Config(dict):
        def copy(self, **overrides):
            return Config({**self, **overrides})

    class FakeFloorplan(fl.Step):
        id = lr.FLOORPLAN

        def __init__(self):
            # Like LibreLane: the step's config has only its own variables; PDN_* is in the flow's.
            self.config = Config({k: v for k, v in SKY130.items() if k.startswith("FP_")})
            self.state_in = fl._done(fl.State({"metrics": {"design__instance__area": 85.0816}}))

        def run_impl(self, *a, **kw):
            seen["util"] = self.config["FP_CORE_UTIL"]
            return fl.State({"metrics": {}})

    out = io.StringIO()
    observer = lr.Observer(EventWriter(out), [{"id": lr.FLOORPLAN}], {})
    original = lr.install_step_hook(fl.Step, observer, SKY130)
    try:
        FakeFloorplan().start()
    finally:
        fl.Step.start = original
    assert seen["util"] < 50
    events = [json.loads(line) for line in out.getvalue().splitlines()]
    warn = [e for e in events if e["event"] == "diagnostic"]
    assert warn and warn[0]["diagnostic"]["severity"] == "warning"
    assert [e["state"] for e in events if e["event"] == "step_finished"] == ["warn"]
