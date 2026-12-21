//! Shared request setup for the GW-07 and GW-10 job integration suites.

use crate::rig::*;
use serde_json::{Value, json};
use synvelis_gateway::*;
use synvelis_project::AssetId;

pub(super) fn asset5() -> ResourceRef {
    ResourceRef::Asset(AssetId::new(5))
}

pub(super) fn gen_args(inputs: &[&ResourceRef]) -> Value {
    json!({
        "provider": "stub",
        "kind": "generation",
        "output": "media",
        "inputs": inputs.iter().map(|r| tagged(r)).collect::<Vec<_>>(),
    })
}

/// Issues the task and the grant the builder produces — the rig's
/// `issue_agent` reuses the grant tag as the task tag, which job
/// scopes deliberately avoid.
pub(super) fn issue_bound(rig: &JobRig, task: &str, grant: Grant) {
    issue_task(&rig.rig.store, task);
    rig.rig.store.issue_grant(grant);
}

pub(super) fn accepted(outcome: GatewayOutcome<Value>) -> OperationId {
    match outcome {
        GatewayOutcome::Accepted { operation } => operation,
        other => panic!("expected Accepted, got {other:?}"),
    }
}

pub(super) fn submit(rig: &mut JobRig, task: &str, grant: &str, args: Value) -> OperationId {
    accepted(
        rig.rig
            .gw
            .handle(&submit_req(task, grant, args), agent())
            .unwrap(),
    )
}

pub(super) fn job_get(rig: &mut JobRig, task: &str, grant: &str, operation: &OperationId) -> Value {
    complete(
        rig.rig
            .gw
            .handle(
                &job_req(
                    JOB_GET_ID,
                    json!({"operation": operation.to_tagged()}),
                    task,
                    grant,
                ),
                agent(),
            )
            .unwrap(),
    )
}

pub(super) fn job_cancel(
    rig: &mut JobRig,
    task: &str,
    grant: &str,
    operation: &OperationId,
) -> Result<Value, ErrorEnvelope> {
    rig.rig
        .gw
        .handle(
            &job_req(
                JOB_CANCEL_ID,
                json!({"operation": operation.to_tagged()}),
                task,
                grant,
            ),
            agent(),
        )
        .map(complete)
}

pub(super) fn media_prepare(
    rig: &mut JobRig,
    task: &str,
    grant: &str,
    media: &str,
) -> Result<Value, ErrorEnvelope> {
    rig.rig
        .gw
        .handle(
            &prepare_req(
                Some(task),
                Some(grant),
                op(
                    MEDIA_REGISTER_ID,
                    create_target("asset", &asset5(), "source"),
                    json!({"media": media}),
                ),
                expected(1),
            ),
            agent(),
        )
        .map(complete)
}

/// One provider key → stubbed job rig with a live task+grant. The
/// builder takes `(grant_tag, task_tag)`.
pub(super) fn jobs_stack(
    stub: ProviderStub,
    task: &str,
    grant: &str,
    grant_builder: impl FnOnce(&str, &str) -> Grant,
) -> JobRig {
    let rig = job_rig(vec![("stub".to_owned(), stub)]);
    issue_bound(&rig, task, grant_builder(grant, task));
    rig
}

pub(super) fn verified_job(rig: &mut JobRig, task: &str, grant: &str) -> (OperationId, String) {
    let operation = submit(rig, task, grant, gen_args(&[]));
    let stub = rig.providers["stub"].clone();
    stub.finish(&stub.job_at(1).unwrap());
    let result = job_get(rig, task, grant, &operation);
    assert_eq!(result["outputs"][0]["lifecycle"], json!("verified"));
    (
        operation,
        result["outputs"][0]["digest"].as_str().unwrap().to_owned(),
    )
}
