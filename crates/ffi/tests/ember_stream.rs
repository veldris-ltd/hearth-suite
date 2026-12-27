//! Ember through the binding surface (P13.2): streaming jobs, the output
//! contract, status, tiers, and SELECTION/CONTEXT reaching the prompt
//! (`AC-AI-10`, `AC-AI-12`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use hearth_ember_bridge::testing::MockBackend;
use hearth_ember_bridge::InferenceBackend;
use hearth_ffi::dto::{EffortDto, EmberRequest, EmberStatusDto, ModuleDto, TaskDto};
use hearth_ffi::{call_json, HearthCore};
use serde_json::{json, Value};

fn core_with(backend: Box<dyn InferenceBackend>) -> (HearthCore, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let core = HearthCore::open(dir.path(), &[3u8; 32], backend).unwrap();
    (core, dir)
}

fn req(task: TaskDto, request: &str, module: Option<ModuleDto>) -> EmberRequest {
    EmberRequest {
        task,
        document: String::new(),
        request: request.to_owned(),
        effort: EffortDto::Fast,
        selection: None,
        context: None,
        module,
    }
}

fn call(core: &mut HearthCore, method: &str, params: &Value) -> Value {
    let reply: Value = serde_json::from_str(&call_json(
        core,
        &json!({ "method": method, "params": params }).to_string(),
    ))
    .unwrap();
    assert!(reply.get("error").is_none(), "{method}: {reply}");
    reply["ok"].clone()
}

/// Poll a job to completion through the JSON surface, collecting the deltas.
fn drain(core: &mut HearthCore, job: &Value) -> (String, Value) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut streamed = String::new();
    loop {
        let poll = call(core, "ember_poll", &json!({ "job": job }));
        streamed.push_str(poll["delta"].as_str().unwrap());
        if poll["done"].as_bool().unwrap() {
            return (streamed, poll);
        }
        assert!(Instant::now() < deadline, "job never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_job_streams_and_ends_with_the_response() {
    let (mut core, _dir) = core_with(Box::new(MockBackend::canned("one two three four")));
    let started = call(
        &mut core,
        "ember_start",
        &json!({"task":"draft","document":"","request":"go","effort":"fast"}),
    );
    let (streamed, last) = drain(&mut core, &started["job"]);
    assert_eq!(streamed, "one two three four");
    assert_eq!(last["response"]["text"], "one two three four");
    assert_eq!(last["response"]["device_local"], true);
    // A finished job is forgotten.
    let reply = call_json(
        &mut core,
        &json!({"method":"ember_poll","params":{"job": started["job"]}}).to_string(),
    );
    assert!(reply.contains("unknown Ember job"), "{reply}");
}

#[test]
fn formula_replies_are_checked_against_the_catalogue() {
    let (core, _dir) = core_with(Box::new(MockBackend::canned("=XLOOKUP(A1,B:B,C:C)")));
    let r = core
        .run_ember(&req(TaskDto::Formula, "x", Some(ModuleDto::Sheets)))
        .unwrap();
    assert_eq!(
        r.rejected.as_deref(),
        Some("Ember couldn't build that formula")
    );

    let (core, _dir) = core_with(Box::new(MockBackend::canned(
        "=SUMIF(A2:A9,\"London\",B2:B9)\nThis adds...",
    )));
    let r = core
        .run_ember(&req(TaskDto::Formula, "x", Some(ModuleDto::Sheets)))
        .unwrap();
    assert_eq!(r.rejected, None);
    assert_eq!(r.text, "=SUMIF(A2:A9,\"London\",B2:B9)");
}

#[test]
fn records_query_replies_become_filters_and_other_queries_stay_prose() {
    let reply = "City is \"Leeds\" and Added is after 2026-01-01";
    let (core, _dir) = core_with(Box::new(MockBackend::canned(reply)));
    let r = core
        .run_ember(&req(TaskDto::Query, "x", Some(ModuleDto::Records)))
        .unwrap();
    let filter = r.filter.expect("a filter");
    assert_eq!(filter.matching, "all");
    assert_eq!(filter.conditions[1].op, "after");
    let wire = serde_json::to_value(&filter).unwrap();
    assert_eq!(
        wire["match"], "all",
        "the shape Records' applyFilterSet takes"
    );

    let (core, _dir) = core_with(Box::new(MockBackend::canned("It means a small house.")));
    let r = core
        .run_ember(&req(TaskDto::Query, "x", Some(ModuleDto::Writer)))
        .unwrap();
    assert_eq!(r.rejected, None);
    assert!(r.filter.is_none());
    assert_eq!(r.text, "It means a small house.");
}

/// AC-AI-10 at the binding surface: selection and context fields arrive in
/// the prompt under their headers.
#[test]
fn ac_ai_10_selection_and_context_pass_through_the_binding() {
    let backend = Arc::new(MockBackend::canned("ok"));
    let (mut core, _dir) = core_with(Box::new(Arc::clone(&backend)));
    call(
        &mut core,
        "run_ember",
        &json!({"task":"rewrite","document":"DOC","request":"tighten","effort":"fast",
                "selection":"PICKED","context":["NOTE-ONE","NOTE-TWO"],"module":"writer"}),
    );
    let prompt = backend.last_prompt();
    assert!(prompt.contains("SELECTION:\nPICKED"), "{prompt}");
    assert!(
        prompt.contains("CONTEXT:\n- NOTE-ONE\n- NOTE-TWO"),
        "{prompt}"
    );
}

/// AC-AI-12: status starts "not installed"; the host's status and backend take
/// over; the active tier is the bundled Phi tier.
#[test]
fn ac_ai_12_status_and_active_tier() {
    let (mut core, _dir) = core_with(Box::new(MockBackend::canned("x")));
    assert_eq!(core.ember_status().state, "not_installed");
    core.set_ember_backend(
        Box::new(MockBackend::canned("x")),
        EmberStatusDto {
            state: "insufficient_memory".into(),
            message: Some("Ember needs at least 6 GB of free memory".into()),
            model: None,
            sha256: None,
        },
    );
    let status = call(&mut core, "ember_status", &json!({}));
    assert_eq!(status["state"], "insufficient_memory");
    let tiers = call(&mut core, "ember_tiers", &json!({}));
    let active: Vec<&Value> = tiers
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["active"] == true)
        .collect();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0]["id"], "phi3_mini");
    assert_eq!(active[0]["bundled"], true);
}

#[test]
fn a_cancelled_job_finishes_early() {
    let words = "w ".repeat(10_000);
    let (mut core, _dir) = core_with(Box::new(MockBackend::canned(&words)));
    let started = call(
        &mut core,
        "ember_start",
        &json!({"task":"draft","document":"","request":"go","effort":"fast"}),
    );
    call(&mut core, "ember_cancel", &json!({ "job": started["job"] }));
    let (_, last) = drain(&mut core, &started["job"]);
    assert_eq!(last["done"], true);
}
