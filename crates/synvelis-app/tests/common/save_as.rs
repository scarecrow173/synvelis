//! Drive the registered `AppService` and its owner pump on a local bundle.

use ruviform_ui::{
    UiRuntime,
    ipc::{ErrorBody, Event},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    path::Path,
    time::{Duration, Instant},
};
use synvelis_app::AppService;

pub fn call(rt: &mut UiRuntime, op: &str, params: Value) -> Result<Value, ErrorBody> {
    rt.dispatch_op("save-as-id", op, params)
        .into_iter()
        .find_map(|event| {
            if let Event::Result {
                id,
                ok,
                data,
                error,
            } = event
                && id == "save-as-id"
            {
                return Some(if ok {
                    Ok(data.expect("result body"))
                } else {
                    Err(error.expect("error body"))
                });
            }
            None
        })
        .expect("actual service result")
}

pub fn request(rt: &mut UiRuntime, target: &Path) -> Value {
    let scope = call(rt, "syn.project.save_as.status", json!({})).unwrap();
    json!({
        "project_id":scope["project_id"],
        "expected_revision":scope["revision"],
        "owner_epoch":scope["owner_epoch"],
        "expected_head":scope["expected_head"],
        "expected_saved_revision":scope["expected_saved_revision"],
        "destination":target,
    })
}

pub fn begin_migration(rt: &mut UiRuntime, target: &Path) -> u64 {
    let mut input = request(rt, target);
    input["migrate_identity"] = json!(true);
    let started = call(rt, "syn.project.save_as.begin", input).unwrap();
    assert_eq!(started["state"], "copying");
    started["job"].as_u64().unwrap()
}

pub fn wait(rt: &mut UiRuntime, service: &RefCell<AppService>, job: u64, expected: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        service.borrow_mut().app_mut().ui_pump();
        let value = call(rt, "syn.project.save_as.status", json!({"job":job})).unwrap();
        if value["state"] == expected {
            return value;
        }
        assert!(
            matches!(value["state"].as_str(), Some("copying" | "adopting")),
            "expected {expected}, got {value}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("Save As job did not finish");
}
