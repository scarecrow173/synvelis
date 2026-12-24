use super::*;

fn button_params(node: &Value, key: &str) -> Option<Value> {
    if node.get("key").and_then(Value::as_str) == Some(key) && node["type"] == "button" {
        return node.get("params").cloned();
    }
    match node {
        Value::Object(m) => m.values().find_map(|v| button_params(v, key)),
        Value::Array(a) => a.iter().find_map(|v| button_params(v, key)),
        _ => None,
    }
}

#[test]
fn stale_import_button_cannot_repin_an_identical_locator_on_another_connection() {
    const LOC: &str = "shared.wav";
    let provider = |id, pcm: &[u8]| {
        FakeProvider::new(id, true, true, true)
            .with_stat(LOC, synvelis_library::Availability::Available)
            .with_asset_bytes(pcm)
    };
    let (mut app, dir) = app_with_import_registry(
        "bound-provider-action",
        vec![provider(1, b"dry"), provider(2, b"wet")],
    );
    let view = open_view(&mut app);
    action(
        &mut app,
        &view,
        json!({"action":"provider.select","provider":PROVIDER_TAG}),
    );
    action(
        &mut app,
        &view,
        json!({"action":"entry.select","locator":LOC}),
    );
    let old = button_params(&proj(&mut app, &view)["spec"], "library.import.submit").unwrap();
    assert_eq!(old["render_provider"], PROVIDER_TAG);
    action(
        &mut app,
        &view,
        json!({"action":"provider.select","provider":PROVIDER_TAG_B}),
    );
    action(
        &mut app,
        &view,
        json!({"action":"entry.select","locator":LOC}),
    );
    let new = button_params(&proj(&mut app, &view)["spec"], "library.import.submit").unwrap();
    assert_eq!(new["locator"], old["locator"]);
    assert_ne!(new["render_provider"], old["render_provider"]);
    let ledger = shared_job_ledger(&app);
    let (mut shell, mut driver) = shell_harness(app);
    let w1 = ready_window(&mut shell, &mut driver);
    let w2 = second_window(&mut shell, &mut driver);
    shell.attach_view(&mut driver, w2, &view, &[]).unwrap();
    let click =
        |id, params| library_intent(&view, id, "library.import.submit", "import.submit", params);
    send_intent(&mut shell, &mut driver, w2, click("queued-from-dry", &old));
    assert!(!result_ok(&driver, w2, "queued-from-dry"));
    let rejected = driver.events_for(w2).into_iter().any(|e| match e {
        Event::Result {
            id,
            error: Some(error),
            ..
        } => id == "queued-from-dry" && error.message == "stale-library-connection",
        _ => false,
    });
    assert!(rejected, "the queued button must report its stale origin");
    assert_eq!(
        jobs_on(&mut shell, &mut driver, w1, "no-stale-job"),
        [] as [Value; 0]
    );
    send_intent(&mut shell, &mut driver, w2, click("current-wet", &new));
    assert!(result_ok(&driver, w2, "current-wet"));
    let job_key = import_key(new["import_id"].as_u64().unwrap());
    let job = wait_job_on(&mut shell, &mut driver, w1, &ledger, &job_key);
    assert_eq!(job["terminal"]["kind"], "committed-live");
    let _ = std::fs::remove_dir_all(dir);
}
