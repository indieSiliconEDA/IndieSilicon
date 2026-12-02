//! `FakeFlow` as a client sees it: through the public API, with the `test-util` feature, and
//! the way the CLI will print events (one JSON line each).

use std::path::PathBuf;
use std::sync::Mutex;

use indie_flow::fake::{FakeFlow, sample_request};
use indie_flow::{CancelToken, Flow, FlowEvent, StepState};

#[test]
fn events_arrive_in_order_and_survive_the_json_line_protocol() {
    let flow = FakeFlow::sample();
    let lines = Mutex::new(Vec::<String>::new());
    let result = flow
        .run(
            sample_request(PathBuf::from("runs/flow/x")),
            &|e| lines.lock().unwrap().push(e.to_line()),
            &CancelToken::new(),
        )
        .unwrap();
    let events: Vec<FlowEvent> = lines
        .into_inner()
        .unwrap()
        .iter()
        .map(|l| FlowEvent::parse_line(l).unwrap().unwrap())
        .collect();

    assert!(matches!(events[0], FlowEvent::FlowStarted { .. }));
    assert!(matches!(
        events.last().unwrap(),
        FlowEvent::FlowFinished { ok: true, .. }
    ));
    let order: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            FlowEvent::StepFinished { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let declared: Vec<String> = result.steps.iter().map(|s| s.id.clone()).collect();
    assert_eq!(order, declared);
    assert!(result.steps.iter().all(|s| s.state == StepState::Ok));
    assert!(result.to_run_json()["flow"]["steps"].is_array());
}
