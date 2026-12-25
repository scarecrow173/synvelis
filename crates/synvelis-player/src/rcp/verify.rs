//! Plugin availability verification — turns authored
//! [`PluginDeclaration`]s plus [`PluginCapabilitySnapshot`] facts
//! into typed [`PluginVerdict`]s.
//!
//! This is the "plugin identity/availability/state restore/port
//! layout/host capability verification" stage of the spec pipeline.
//! It is deliberately *pure*: every verdict is derived from pinned
//! inputs, never from host probing, and every failure mode maps to
//! an explicit verdict so the selector can fail closed with a
//! machine-readable reason instead of guessing plugin state.

use std::collections::HashMap;

use super::model::{
    AccessState, DeclaredPort, PluginCapabilitySnapshot, PluginDeclaration, StateRestoreSupport,
};

/// Typed executability verdict for one plugin declaration.
///
/// Ordering matters for evidence: `Live` is the only verdict that
/// permits live execution. Every other variant names the concrete
/// missing/unavailable fact — the resolver must never collapse them
/// into a generic "missing plugin" because the remediation differs
/// (install vs. restore state vs. substitute render vs. block).
#[derive(Clone, Debug, PartialEq)]
pub enum PluginVerdict {
    /// Plugin verified usable live: installed, accessible, format
    /// supported, version/digest evidence consistent, port layout
    /// matches, state restore verified (or stateless by design —
    /// nothing to restore), automation identity complete.
    Live,
    /// No environment entry for the plugin key — binary not
    /// installed or never scanned.
    Missing,
    /// Plugin found but the environment denies access (ACL,
    /// quarantine, sandbox).
    Denied {
        /// Machine-readable denial detail.
        reason: String,
    },
    /// Host does not support the plugin format at all.
    UnsupportedFormat,
    /// Environment resolved a different version or binary digest
    /// than the project pinned — identity drift, fail closed.
    IdentityDrift {
        /// Which evidence field drifted.
        field: IdentityField,
        /// Authored expectation.
        expected: String,
        /// Environment-resolved value.
        found: String,
    },
    /// Advertised port layout differs from the authored
    /// declaration — substitution evidence cannot be trusted.
    PortLayoutMismatch {
        /// Declared ports absent from the environment layout.
        missing: Vec<DeclaredPort>,
        /// Environment ports not present in the declaration.
        extra: Vec<DeclaredPort>,
    },
    /// Opaque plugin state cannot be restored (status `Missing`/
    /// `Unknown`, capture quality insufficient, or environment
    /// reports no verified restore path).
    StateUnknown,
    /// State exists but the host cannot restore it — distinct from
    /// `StateUnknown` (evidence absent) because a substitute-render
    /// decision may treat verified-state plugins differently. Also
    /// covers a declaration that is not stateless-consistent while
    /// the environment reports no state restore: either way the
    /// host cannot reproduce the declared state evidence.
    StateUnsupported,
    /// Automation/parameter identities referenced by the project do
    /// not resolve inside the declared layout — semantic editing is
    /// also blocked for this node.
    AutomationIdentityIncomplete,
}

/// Which identity evidence field drifted.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum IdentityField {
    /// Version string.
    Version,
    /// Binary content digest.
    BinaryDigest,
}

/// Verifies one plugin declaration against the capability
/// snapshot. Pure and deterministic; order of checks is fixed so
/// the *first* failing fact wins (documented evidence priority:
/// presence → access → format → identity → layout → automation
/// identity → state restore).
#[must_use]
pub fn verify_plugin(decl: &PluginDeclaration, caps: &PluginCapabilitySnapshot) -> PluginVerdict {
    let Some(env) = caps.get(&decl.identity) else {
        return PluginVerdict::Missing;
    };
    if !env.installed {
        return PluginVerdict::Missing;
    }
    if let AccessState::Denied { reason } = &env.access {
        return PluginVerdict::Denied {
            reason: reason.clone(),
        };
    }
    if !env.format_supported {
        return PluginVerdict::UnsupportedFormat;
    }
    if let Some(version) = &env.resolved_version
        && *version != decl.identity.version
    {
        return PluginVerdict::IdentityDrift {
            field: IdentityField::Version,
            expected: decl.identity.version.clone(),
            found: version.clone(),
        };
    }
    if let (Some(expected), Some(found)) =
        (&decl.identity.binary_digest, &env.resolved_binary_digest)
        && expected != found
    {
        return PluginVerdict::IdentityDrift {
            field: IdentityField::BinaryDigest,
            expected: expected.clone(),
            found: found.clone(),
        };
    }
    let Some(advertised) = &env.advertised_ports else {
        return PluginVerdict::PortLayoutMismatch {
            missing: decl.declared_ports.clone(),
            extra: Vec::new(),
        };
    };
    let (missing, extra) = layout_diff(&decl.declared_ports, advertised);
    if !missing.is_empty() || !extra.is_empty() {
        return PluginVerdict::PortLayoutMismatch { missing, extra };
    }
    if !decl.automation_identity_complete {
        return PluginVerdict::AutomationIdentityIncomplete;
    }
    match env.state_restore {
        StateRestoreSupport::Verified => {
            if decl.state.status != synvelis_project::OpaqueStateStatus::Known
                || decl.state.digest.is_none()
                || !decl.state.quality.exact_eligible()
            {
                return PluginVerdict::StateUnknown;
            }
            PluginVerdict::Live
        }
        StateRestoreSupport::Unsupported => {
            // The environment reports the plugin has no state
            // save/restore. A stateless-by-design declaration has
            // nothing to restore and verifies `Live`; every other
            // declaration still expects state the host cannot
            // restore and keeps failing closed.
            if decl.state.stateless() {
                PluginVerdict::Live
            } else {
                PluginVerdict::StateUnsupported
            }
        }
        StateRestoreSupport::Unknown => PluginVerdict::StateUnknown,
    }
}

// A declared port includes its complete payload format. Compare multisets
// rather than sequence order, preserving each missing or extra occurrence
// in source order for deterministic evidence. The lookup never iterates
// the hash table, so its seed cannot affect the verdict or receipt.
fn unmatched_ports(expected: &[DeclaredPort], observed: &[DeclaredPort]) -> Vec<DeclaredPort> {
    let mut counts = HashMap::with_capacity(observed.len());
    for port in observed {
        *counts.entry(port).or_insert(0_usize) += 1;
    }
    expected
        .iter()
        .filter_map(|port| {
            if let Some(count) = counts.get_mut(port)
                && *count > 0
            {
                *count -= 1;
                None
            } else {
                Some(port.clone())
            }
        })
        .collect()
}

fn layout_diff(
    declared: &[DeclaredPort],
    advertised: &[DeclaredPort],
) -> (Vec<DeclaredPort>, Vec<DeclaredPort>) {
    (
        unmatched_ports(declared, advertised),
        unmatched_ports(advertised, declared),
    )
}

/// Verifies every plugin node of a snapshot, returning verdicts
/// keyed by node id. Non-plugin nodes are not included — callers
/// treat their absence as implicitly `Live`.
#[must_use]
pub fn verify_snapshot(
    nodes: &std::collections::BTreeMap<super::model::RcpNodeId, super::model::ResolvedNode>,
    caps: &PluginCapabilitySnapshot,
) -> std::collections::BTreeMap<super::model::RcpNodeId, PluginVerdict> {
    nodes
        .iter()
        .filter_map(|(id, node)| {
            node.plugin
                .as_ref()
                .map(|decl| (*id, verify_plugin(decl, caps)))
        })
        .collect()
}
