//! Read-only product projection for the Signal Flow tab.
//!
//! A published routing plan is not confirmed playback. Plugin bindings,
//! artifact evidence and callback generation are deliberately independent.

use ruviform_ui::view::{
    A11ySpec, CellValue, ComponentSpec, ComponentVisualState, LabelSpec, TableSpec,
};
use synvelis_project::{
    ProcessorBinding, ProcessorId, ProjectId, ProjectRevision, RoutingActivationReceipt,
    RoutingActivationState, RoutingFault, RoutingSourceMap,
};
use synvelis_workspace::{ProjectSession, RenderValidity};

use crate::{
    control_route::AppControlRoute,
    screens::{key, panel},
};

const MAX_UNRESOLVED_ROWS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Runtime {
    Unverified,
    Published(u64),
    Current(u64),
    LastGood {
        revision: ProjectRevision,
        generation: u64,
        fault: RoutingFault,
    },
}

/// Bounded, display-only snapshot consumed by the product Signal Flow tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderAvailabilityView {
    project: ProjectId,
    configured: ProjectRevision,
    runtime: Runtime,
    unresolved: Vec<(ProcessorId, String)>,
    unresolved_omitted: usize,
}

pub(crate) fn runtime(
    session: &ProjectSession,
    receipt: Option<&RoutingActivationReceipt>,
    map: Option<&RoutingSourceMap>,
    active: u64,
) -> Runtime {
    let (Some(receipt), Some(map)) = (receipt, map) else {
        return Runtime::Unverified;
    };
    let Some(attempt) = &receipt.build_key else {
        return Runtime::Unverified;
    };
    let project = session.project().project_id;
    let configured = session.revision();
    if attempt.project_id != project
        || attempt.project_revision != configured
        || map.project_id != project
        || map.build_key.project_id != project
        || map.build_key.project_revision != map.project_revision
        || attempt.runtime_instance != map.build_key.runtime_instance
        || attempt.device_clock_epoch != map.build_key.device_clock_epoch
    {
        return Runtime::Unverified;
    }
    let latest_plan = map.project_revision == configured && map.build_key == *attempt;
    let observed_map = active != 0
        && active == map.generation
        && receipt.observed_active_generation == Some(active);
    match receipt.state {
        RoutingActivationState::Published {
            project_revision,
            generation,
        } if latest_plan
            && project_revision == configured
            && generation == map.generation
            && receipt.published_generation == Some(generation) =>
        {
            Runtime::Published(generation)
        }
        RoutingActivationState::Active {
            project_revision,
            generation,
            epoch,
        } if latest_plan
            && project_revision == configured
            && epoch == attempt.device_clock_epoch
            && observed_map
            && generation == active =>
        {
            Runtime::Current(active)
        }
        RoutingActivationState::Blocked {
            fault,
            last_good_generation,
        }
        | RoutingActivationState::Failed {
            fault,
            last_good_generation,
        } if observed_map
            && last_good_generation == Some(active)
            && receipt.last_good_generation == Some(active)
            && receipt.fault == Some(fault)
            && map.project_revision.0 < configured.0 =>
        {
            Runtime::LastGood {
                revision: map.project_revision,
                generation: active,
                fault,
            }
        }
        _ => Runtime::Unverified,
    }
}

/// Read only the actual attached route's activation receipt and map identity
/// on the non-RT UI pump. The legacy graph map stays borrowed in its bridge;
/// the split owner exposes the same evidence through its control-side getters.
pub(crate) fn runtime_from_route(
    session: &ProjectSession,
    route: Option<AppControlRoute<'_>>,
) -> Runtime {
    match route {
        Some(AppControlRoute::Legacy(engine)) => engine.with_probe_bridge(|bridge| {
            let engine = bridge.engine();
            runtime(
                session,
                engine.receipt(),
                engine.source_map(),
                engine.rt_status().active_generation,
            )
        }),
        Some(AppControlRoute::Split(control)) => runtime(
            session,
            control.receipt().as_ref(),
            control.source_map().as_ref(),
            control.rt_status().active_generation,
        ),
        None => Runtime::Unverified,
    }
}

/// Refresh runtime evidence on any pump; only rebuild design-time rows for
/// a different project/revision. Ordinary audio callbacks own no projection.
pub(crate) fn update(
    state: &mut Option<RenderAvailabilityView>,
    session: &ProjectSession,
    runtime: Runtime,
) {
    if let Some(current) = state
        && current.project == session.project().project_id
        && current.configured == session.revision()
    {
        current.runtime = runtime;
    } else {
        *state = Some(project(session, runtime));
    }
}

fn project(session: &ProjectSession, runtime: Runtime) -> RenderAvailabilityView {
    // Revision-scoped, non-RT metadata inspection. Bound the allocated
    // display rows, not the number of bindings checked: an unrelated
    // resolved prefix must never hide later missing plugins.
    let mut missing = session
        .project()
        .routing
        .processors
        .iter()
        .filter(|(_, processor)| matches!(&processor.binding, ProcessorBinding::Unresolved { .. }));
    let unresolved = missing
        .by_ref()
        .take(MAX_UNRESOLVED_ROWS)
        .map(|(id, processor)| (*id, processor.name.clone()))
        .collect();
    let unresolved_omitted = missing.count();
    RenderAvailabilityView {
        project: session.project().project_id,
        configured: session.revision(),
        runtime,
        unresolved,
        unresolved_omitted,
    }
}

fn label(id: &str, text: String) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(id),
        text,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn availability_labels(view: &RenderAvailabilityView) -> Vec<ComponentSpec> {
    let runtime = match view.runtime {
        Runtime::Unverified => "Runtime: activation unverified for configured revision".to_owned(),
        Runtime::Published(generation) => {
            format!("Runtime: published generation {generation}, activation not confirmed")
        }
        Runtime::Current(generation) => format!(
            "Runtime: active configured revision {} (generation {generation})",
            view.configured.0
        ),
        Runtime::LastGood {
            revision,
            generation,
            fault,
        } => format!(
            "Runtime: last-good revision {} active (generation {generation}); configured build: {fault:?}",
            revision.0
        ),
    };
    vec![
        label(
            "signal_flow.render.configured",
            format!("Configured revision {}", view.configured.0),
        ),
        label("signal_flow.render.runtime", runtime),
        label(
            "signal_flow.render.artifact",
            format!(
                "Render artifact: {} (not evaluated); exact replay not established",
                RenderValidity::Unknown.label()
            ),
        ),
    ]
}

pub(crate) fn spec(view: &RenderAvailabilityView) -> ComponentSpec {
    let mut children = availability_labels(view);
    if !view.unresolved.is_empty() {
        children.push(ComponentSpec::Table(TableSpec {
            key: key("signal_flow.render.unresolved"),
            columns: ["Processor", "Name", "Binding / editability"]
                .map(str::to_owned)
                .to_vec(),
            rows: view
                .unresolved
                .iter()
                .map(|(id, name)| {
                    [
                        id.to_tagged(),
                        name.clone(),
                        "Plugin binding unresolved; project remains editable".to_owned(),
                    ]
                    .into_iter()
                    .map(|text| Some(CellValue::Text(text)))
                    .collect()
                })
                .collect(),
            selection: None,
            visual: ComponentVisualState::default(),
            a11y: A11ySpec {
                label: Some("Unresolved plugin bindings".to_owned()),
                ..A11ySpec::default()
            },
        }));
    }
    if view.unresolved_omitted > 0 {
        children.push(label(
            "signal_flow.render.truncated",
            format!(
                "{} additional unresolved plugin bindings not shown (showing first {MAX_UNRESOLVED_ROWS})",
                view.unresolved_omitted
            ),
        ));
    }
    panel("signal_flow.render", Some("Render availability"), children)
}
