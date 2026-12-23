//! Solo-in-place audibility. Strip membership is not permission to open
//! every edge out of that strip: e.g. a return's supplier may feed the
//! wet route without reopening its independent dry route.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{ControlModel, RoutingModel, StripId, reach_forward, reach_reverse};

/// Persisted mixer behavior. Missing in pre-v25 projects.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SoloRoutingPolicy {
    /// Historic behavior: both endpoints belong to the audible strip set.
    #[default]
    LegacyStripSet,
    /// Pass only paths through a selected unmuted strip to the master.
    InPlacePaths,
}

impl SoloRoutingPolicy {
    #[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip predicate takes a borrowed field
    pub(super) fn is_legacy(&self) -> bool {
        *self == Self::LegacyStripSet
    }
}

/// One precomputed, non-RT routing decision for the current control values.
pub struct AudibleRoutes {
    pub(super) strips: BTreeSet<StripId>,
    // None = endpoint membership; Some(empty) = solo is armed but no path passes.
    paths: Option<BTreeSet<(StripId, StripId)>>,
}

impl AudibleRoutes {
    /// Whether this strip participates in the audible mix. Use only for a
    /// strip-local operation; this does not authorize any outgoing connection.
    #[must_use]
    pub fn contains_strip(&self, strip: StripId) -> bool {
        self.strips.contains(&strip)
    }

    /// Whether a currently enabled connection may carry signal between these strips.
    #[must_use]
    pub fn allows(&self, from: StripId, to: StripId) -> bool {
        self.paths.as_ref().map_or_else(
            || self.strips.contains(&from) && self.strips.contains(&to),
            |paths| paths.contains(&(from, to)),
        )
    }
}

impl RoutingModel {
    /// Calculate once per graph build. Never alters the saved connections,
    /// faders, send gains, or the separate recording/monitor path.
    #[must_use]
    pub fn audible_routes(&self, control: &ControlModel) -> AudibleRoutes {
        if self.solo_policy == SoloRoutingPolicy::LegacyStripSet {
            return AudibleRoutes {
                strips: self.legacy_audible_strips(control),
                paths: None,
            };
        }
        let soloed: BTreeSet<_> = self
            .strips
            .keys()
            .copied()
            .filter(|s| self.strip_soloed(control, *s))
            .collect();
        let live: BTreeSet<_> = self
            .strips
            .keys()
            .copied()
            .filter(|s| !self.strip_muted(control, *s))
            .collect();
        if soloed.is_empty() {
            return AudibleRoutes {
                strips: live,
                paths: None,
            };
        }
        let mut graph: BTreeMap<_, _> = self.enabled_strip_edges();
        graph.retain(|src, sinks| {
            sinks.retain(|dst| live.contains(dst));
            live.contains(src) && !sinks.is_empty()
        });
        let outputs = self
            .buses
            .get(&self.master)
            .map(|m| m.strip)
            .into_iter()
            .filter(|s| live.contains(s))
            .collect();
        let to_master = reach_reverse(&graph, &outputs);
        let seeds: BTreeSet<_> = soloed.intersection(&to_master).copied().collect();
        let upstream = reach_reverse(&graph, &seeds);
        let downstream = reach_forward(&graph, &seeds);
        let mut strips = seeds;
        let mut paths = BTreeSet::new();
        for (src, sinks) in graph {
            for dst in sinks {
                if upstream.contains(&dst)
                    || (downstream.contains(&src) && to_master.contains(&dst))
                {
                    paths.insert((src, dst));
                    strips.extend([src, dst]);
                }
            }
        }
        AudibleRoutes {
            strips,
            paths: Some(paths),
        }
    }
}
