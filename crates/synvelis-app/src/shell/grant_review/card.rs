use ruviform_ui::view::{
    A11ySpec, ButtonSpec, ComponentSpec, ComponentVisualState, LabelSpec, ViewSpec,
};
use synvelis_gateway::PolicyInstant;
use synvelis_workspace::gateway_ui::GatewayNoteReview;
use synvelis_workspace::{
    ApprovalSurface, EngineApplyState, OwnerExplanation, ProjectSession, ScopeExplanation,
    SurfaceDecision,
};

use super::{Phase, TARGET, TITLE};
use crate::screens::{key, panel};

fn label(name: &str, text: String) -> ComponentSpec {
    ComponentSpec::Label(LabelSpec {
        key: key(name),
        a11y: A11ySpec::default(),
        text,
        visual: ComponentVisualState::default(),
    })
}

fn button(action: &str, label: &str, generation: u64) -> ComponentSpec {
    ComponentSpec::Button(ButtonSpec {
        key: key(&format!("review.{action}")),
        label: label.into(),
        target: TARGET.into(),
        action: format!("{generation}.{action}"),
        params: None,
        visual: ComponentVisualState::default(),
        a11y: A11ySpec::default(),
    })
}

fn note_target(surface: &ApprovalSurface) -> String {
    let note = &surface.midi_notes()[0];
    format!("{}  /  {}", note.source, note.note)
}

fn note_change(surface: &ApprovalSurface) -> String {
    let args = &surface.commands()[0].args;
    format!(
        "Add key {} at tick {} for {} ticks, velocity {}",
        args["key"], args["range"]["start"], args["range"]["len"], args["velocity"]
    )
}

pub(super) fn confirmation(surface: &ApprovalSurface) -> String {
    format!(
        "{} at revision {}\n{}\n{}\nProposal {}\nDigest {}\nApproval only. Apply is a separate step.",
        surface.project().to_tagged(),
        surface.base_revision().0,
        note_change(surface),
        note_target(surface),
        surface.proposal().as_str(),
        surface.digest().as_str()
    )
}

pub(super) fn opening() -> ViewSpec {
    ViewSpec {
        root: panel(
            "review.root",
            Some(TITLE),
            vec![label("review.state", "Checking local review…".into())],
        ),
    }
}

fn expiry(at: Option<PolicyInstant>) -> String {
    at.map_or_else(|| "no expiry".into(), |t| format!("expires at {} ms", t.0))
}

fn scope(scope: &ScopeExplanation) -> String {
    match scope {
        ScopeExplanation::Exact { resources, .. } => {
            format!("Exact scope · {}", resources.join(", "))
        }
        ScopeExplanation::Snapshot {
            resources,
            captured_revision,
            ..
        } => format!(
            "Scope at revision {captured_revision} · {}",
            resources.join(", ")
        ),
        ScopeExplanation::Dynamic {
            kinds,
            owners,
            range_bound,
            max_members,
            include_future,
        } => {
            let owners = match owners {
                OwnerExplanation::Any => "any owner".to_owned(),
                OwnerExplanation::OneOf { refs, .. } => refs.join(", "),
                _ => "unknown owner".to_owned(),
            };
            let limit = max_members.map_or_else(|| "unlimited".to_owned(), |n| n.to_string());
            let kinds = kinds
                .iter()
                .map(|k| format!("{k:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "Dynamic scope · {kinds} · {owners} · range bound {range_bound} · limit {limit} · future members {include_future}"
            )
        }
        _ => "Unknown scope".into(),
    }
}

fn details(review: &GatewayNoteReview, rows: &mut Vec<ComponentSpec>) {
    let s = review.surface();
    rows.push(label(
        "review.project",
        format!(
            "{}  ·  Base revision {}  ·  Proposed by {}",
            s.project().to_tagged(),
            s.base_revision().0,
            s.owner().id()
        ),
    ));
    rows.push(label("review.change", note_change(s)));
    rows.push(label("review.target", note_target(s)));
    let clips = s
        .linked_sources()
        .iter()
        .flat_map(|link| link.clips.iter().map(String::as_str))
        .collect::<Vec<_>>();
    rows.push(label(
        "review.linked",
        format!(
            "Linked clips affected · {}",
            if clips.is_empty() {
                "None".into()
            } else {
                clips.join(", ")
            }
        ),
    ));
    rows.push(label(
        "review.proposal",
        format!(
            "Proposal {}  ·  {}",
            s.proposal().as_str(),
            expiry(Some(s.expires_at()))
        ),
    ));
    rows.push(label(
        "review.digest",
        format!("Digest {}", s.digest().as_str()),
    ));
    if let Some(task) = review.task() {
        let status = if task.validity.live(review.now()) {
            "active"
        } else {
            "inactive"
        };
        rows.push(label(
            "review.task",
            format!(
                "Task {}  ·  {} on {}  ·  {status}, {}",
                task.task.as_str(),
                task.principal.id(),
                task.project.to_tagged(),
                expiry(task.validity.expires_at)
            ),
        ));
    }
    if let Some(grant) = s.grant_explanation() {
        let status = if grant.expiry.revoked {
            "revoked"
        } else if grant.expiry.live {
            "active"
        } else {
            "expired"
        };
        let budget = grant.budget.apply_budget.map_or_else(
            || "unlimited applies".to_owned(),
            |limit| format!("{} / {limit} applies used", grant.budget.applies_consumed),
        );
        rows.push(label(
            "review.grant",
            format!(
                "Grant {}  ·  {}  ·  {status}, {}  ·  {budget}",
                grant.grant.as_str(),
                grant.mode.name(),
                expiry(grant.expiry.expires_at),
            ),
        ));
        rows.push(label("review.scope", scope(&grant.scope)));
        for (i, note) in grant.notes.iter().enumerate() {
            rows.push(label(&format!("review.scope.note.{i}"), (*note).to_owned()));
        }
    }
    if let SurfaceDecision::Granted(record) = s.decision() {
        rows.push(label(
            "review.approval",
            format!("Approval receipt {}", record.approval.as_str()),
        ));
    }
}

pub(super) fn spec(
    review: Option<&GatewayNoteReview>,
    phase: &Phase,
    generation: u64,
    session: &ProjectSession,
) -> ViewSpec {
    let mut rows = Vec::new();
    if let Some(review) = review {
        details(review, &mut rows);
    }
    let status = match phase {
        Phase::Waiting => "Pending local approval".into(),
        Phase::Confirming => "Waiting for local confirmation".into(),
        Phase::Approved => "Approved · Apply separately to edit the project".into(),
        Phase::Accepted(id) => format!("Accepted · Pending commit for {}", id.to_tagged()),
        Phase::Committed(receipt) => {
            if let Some(operation) = receipt.operation {
                rows.push(label(
                    "review.operation",
                    format!(
                        "Operation {}  ·  Commit {}",
                        operation.to_tagged(),
                        receipt.commit.to_tagged()
                    ),
                ));
            }
            format!(
                "Committed · Revision {} → {}  ·  Journal sequence {}",
                receipt.base_revision.0, receipt.revision.0, receipt.journal_seq
            )
        }
        Phase::Undone => "Undone".into(),
        Phase::Redone => "Redone".into(),
        Phase::Rejected(reason) => format!("Rejected · {reason}"),
        Phase::Indeterminate(reason) => format!("Indeterminate · {reason}"),
        Phase::Unavailable(reason) => format!("Unavailable · {reason}"),
    };
    rows.push(label("review.state", status));
    if let Some(review) = review {
        let engine = match review.engine_state() {
            None => "not requested".into(),
            Some(EngineApplyState::Applied { at_revision }) => {
                format!("Applied at revision {at_revision}")
            }
            Some(EngineApplyState::Pending) => "pending".into(),
            Some(EngineApplyState::Failed { reason }) => format!("failed · {reason}"),
            Some(_) => "unconfirmed".into(),
        };
        let saved = session
            .controller()
            .saved()
            .map_or_else(|| "none".into(), |s| format!("revision {}", s.revision.0));
        rows.push(label(
            "review.publication",
            format!(
                "Live revision {}  ·  Engine {engine}  ·  Saved {saved}",
                session.revision().0
            ),
        ));
    }
    if let Some((action, label)) = phase.button() {
        rows.push(button(action, label, generation));
    }
    ViewSpec {
        root: panel("review.root", Some(TITLE), rows),
    }
}
