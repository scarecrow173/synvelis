//! Solo-in-place audibility. Strip membership is not permission to open
//! every edge out of that strip: e.g. a return's supplier may feed the
//! wet route without reopening its independent dry route.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{
    ConnectionKind, ControlModel, RoutingConnectionId, RoutingModel, SendMuteFollow, SendTap,
    StripId, StripOwner, reach_forward, reach_reverse,
};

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
    // Advanced policy identifies each enabled connection separately. Pair
    // reachability is an intermediate computation, never a send grant.
    connections: Option<BTreeMap<RoutingConnectionId, (StripId, StripId)>>,
    // An audio relay that would open an unselected track's own independent
    // sources. The V1 graph must refuse rather than mix an unqualified route.
    unsupported_safe_relay: Option<StripId>,
}

impl AudibleRoutes {
    /// Whether this strip participates in the audible mix. Use only for a
    /// strip-local operation; this does not authorize any outgoing connection.
    #[must_use]
    pub fn contains_strip(&self, strip: StripId) -> bool {
        self.strips.contains(&strip)
    }

    /// Whether at least one enabled path between these strips may carry signal.
    /// In the advanced policy this is an aggregate, not permission for
    /// each parallel send. Use [`Self::allows_connection`] for lowering.
    #[must_use]
    pub fn allows(&self, from: StripId, to: StripId) -> bool {
        self.paths.as_ref().map_or_else(
            || self.strips.contains(&from) && self.strips.contains(&to),
            |paths| paths.contains(&(from, to)),
        )
    }

    /// A non-selected track whose new safe-only audio route would mix
    /// independent local sources with relayed signal. Until source admission
    /// is separated from relay participation, execution must refuse this plan.
    #[must_use]
    pub const fn unsupported_safe_relay(&self) -> Option<StripId> {
        self.unsupported_safe_relay
    }

    /// The authority for a specific enabled connection. Legacy/default
    /// projects keep their original pair verdicts.
    #[must_use]
    pub fn allows_connection(&self, id: RoutingConnectionId, from: StripId, to: StripId) -> bool {
        self.connections.as_ref().map_or_else(
            || self.allows(from, to),
            |allowed| allowed.get(&id) == Some(&(from, to)),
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
                connections: None,
                unsupported_safe_relay: None,
            };
        }
        if self.has_advanced_solo_policy() {
            return self.advanced_audible_routes(control);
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
                connections: None,
                unsupported_safe_relay: None,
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
            connections: None,
            unsupported_safe_relay: None,
        }
    }

    // V1 uses the same DAG/master path rule for explicit solo. A safe
    // strip is a downstream-only seed; it must not promote upstream
    // music suppliers. In contrast, sidechain key dependencies are
    // deliberate input routes and may be supplied without reopening dry
    // or independent wet paths from their source.
    fn advanced_audible_routes(&self, control: &ControlModel) -> AudibleRoutes {
        let live: BTreeSet<_> = self
            .strips
            .keys()
            .copied()
            .filter(|strip| !self.strip_muted(control, *strip))
            .collect();
        let soloed: BTreeSet<_> = self
            .strips
            .keys()
            .copied()
            .filter(|strip| self.strip_soloed(control, *strip))
            .collect();
        let mut edges = self.source_eligible_edges(&live);
        // A muted destination may process inputs only to supply its own
        // explicit pre-send exception. Reverse closure from unmuted
        // strips cannot invent any Main/Post/Sidechain bypass at a muted
        // source, because those outgoing edges were removed first.
        let relay = reach_reverse(&edge_graph(edges.iter()), &live);
        edges.retain(|edge| relay.contains(&edge.to));
        if soloed.is_empty() {
            return advanced_result(&edges, relay, None);
        }

        let graph = edge_graph(edges.iter());
        let outputs = self
            .buses
            .get(&self.master)
            .map(|master| master.strip)
            .into_iter()
            .filter(|strip| live.contains(strip))
            .collect();
        let to_master = reach_reverse(&graph, &outputs);
        let explicit: BTreeSet<_> = soloed.intersection(&to_master).copied().collect();
        let upstream = reach_reverse(&graph, &explicit);
        let downstream = reach_forward(&graph, &explicit);
        // A sidechain carries a key, not the receiving strip's dry audio.
        // Safe must not traverse a key edge forward and thereby seed an
        // otherwise unselected receiver. Selected targets can still
        // receive their key dependencies through the separate reverse rule.
        let audio_graph = edge_graph(
            edges
                .iter()
                .filter(|edge| edge.kind != ConnectionKind::Sidechain),
        );
        let audio_to_master = reach_reverse(&audio_graph, &outputs);
        let safe: BTreeSet<_> = self
            .strips
            .values()
            .filter(|strip| {
                strip.solo_safe && live.contains(&strip.id) && audio_to_master.contains(&strip.id)
            })
            .map(|strip| strip.id)
            .collect();
        let safe_downstream = reach_forward(&audio_graph, &safe);
        let safe_path: BTreeSet<_> = safe_downstream
            .intersection(&audio_to_master)
            .copied()
            .collect();
        let keys: BTreeSet<_> = edges
            .iter()
            .filter(|edge| edge.kind == ConnectionKind::Sidechain && safe_path.contains(&edge.to))
            .map(|edge| edge.from)
            .collect();
        let key_inputs = reach_reverse(&graph, &keys);

        let explicit_edge = |edge: &AudibleEdge| {
            upstream.contains(&edge.to)
                || (downstream.contains(&edge.from) && to_master.contains(&edge.to))
        };
        let safe_audio_edge = |edge: &AudibleEdge| {
            edge.kind != ConnectionKind::Sidechain
                && safe_path.contains(&edge.from)
                && audio_to_master.contains(&edge.to)
        };
        let unsupported_safe_relay =
            self.unqualified_safe_relay(&edges, &safe, &explicit_edge, &safe_audio_edge);
        edges.retain(|edge| {
            edge.from != edge.to
                && (explicit_edge(edge)
                    || safe_audio_edge(edge)
                    || (edge.kind == ConnectionKind::Sidechain && safe_path.contains(&edge.to))
                    || key_inputs.contains(&edge.to))
        });
        let mut participants = explicit;
        participants.extend(safe);
        advanced_result(&edges, participants, unsupported_safe_relay)
    }

    // Existing explicit-solo routes remain qualified. A distinct safe-only
    // outgoing edge from a non-safe track relay cannot be certified: the
    // current lowerer combines its own clips/live input/generators with
    // incoming signal. Do not silently open that independent source.
    fn unqualified_safe_relay(
        &self,
        edges: &[AudibleEdge],
        safe: &BTreeSet<StripId>,
        explicit_edge: &impl Fn(&AudibleEdge) -> bool,
        safe_audio_edge: &impl Fn(&AudibleEdge) -> bool,
    ) -> Option<StripId> {
        edges
            .iter()
            .filter(|edge| {
                edge.from != edge.to
                    && safe_audio_edge(edge)
                    && !explicit_edge(edge)
                    && !safe.contains(&edge.from)
                    && self
                        .strips
                        .get(&edge.from)
                        .is_some_and(|strip| matches!(strip.owner, StripOwner::Track(_)))
            })
            .map(|edge| edge.from)
            .min()
    }

    fn source_eligible_edges(&self, live: &BTreeSet<StripId>) -> Vec<AudibleEdge> {
        self.connections
            .values()
            .filter(|conn| conn.enabled)
            .filter_map(|conn| {
                let from = self.strip_of_port(self.ports.get(&conn.source)?)?;
                let to = self.strip_of_port(self.ports.get(&conn.destination)?)?;
                let ignores_mute = match conn.kind {
                    ConnectionKind::Send(id) => self.sends.get(&id).is_some_and(|send| {
                        send.connection == conn.id
                            && send.tap == SendTap::PreFader
                            && send.mute_follow == SendMuteFollow::IgnoreSourceMute
                    }),
                    _ => false,
                };
                (live.contains(&from) || ignores_mute).then_some(AudibleEdge {
                    id: conn.id,
                    from,
                    to,
                    kind: conn.kind,
                })
            })
            .collect()
    }
}

// The graph is used solely for reachability; the returned edge list
// retains the independently admitted ConnectionIds (parallel sends).
struct AudibleEdge {
    id: RoutingConnectionId,
    from: StripId,
    to: StripId,
    kind: ConnectionKind,
}

fn edge_graph<'a>(
    edges: impl Iterator<Item = &'a AudibleEdge>,
) -> BTreeMap<StripId, BTreeSet<StripId>> {
    let mut graph: BTreeMap<StripId, BTreeSet<StripId>> = BTreeMap::new();
    for edge in edges {
        if edge.from != edge.to {
            graph.entry(edge.from).or_default().insert(edge.to);
        }
    }
    graph
}

fn advanced_result(
    edges: &[AudibleEdge],
    mut strips: BTreeSet<StripId>,
    unsupported_safe_relay: Option<StripId>,
) -> AudibleRoutes {
    for edge in edges {
        strips.extend([edge.from, edge.to]);
    }
    AudibleRoutes {
        strips,
        paths: Some(edges.iter().map(|edge| (edge.from, edge.to)).collect()),
        connections: Some(
            edges
                .iter()
                .map(|edge| (edge.id, (edge.from, edge.to)))
                .collect(),
        ),
        unsupported_safe_relay,
    }
}
