//! #1516: persisted policy and `ConnectionId` routing contracts. Software
//! PCM is exercised independently in the player/render suites.
use synvelis_project::routing::SoloRoutingPolicy;
use synvelis_project::{
    BusKind, Command, ConnectionKind, CounterIdGenerator, Error, ExplicitConversionPolicy,
    InMemoryStore, PluginRef, PortDirection, PortOwner, PortRole, ProcessorBinding, Project,
    ProjectController, ProjectId, ProjectOp, ProjectStore, RoutingConnectionId, RoutingEdit,
    RoutingEditIntent, SCHEMA_VERSION, SemanticPortId, SendId, SendMuteFollow, SendRef, SendTap,
    SnapshotEnvelope, StripId, StripRef, port_capability_generation, routing_fingerprint,
};

fn controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(0x1516), "policy"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn apply(c: &mut ProjectController, op: ProjectOp) {
    c.apply(Command {
        expected_revision: c.live_revision(),
        op,
    })
    .unwrap();
}

fn track(c: &mut ProjectController) -> StripId {
    apply(
        c,
        ProjectOp::AddTrack {
            name: "track".into(),
        },
    );
    let id = *c.live().tracks.keys().next_back().unwrap();
    apply(c, ProjectOp::AddTrackStrip { track_id: id });
    c.live().routing.strip_of_track(id).unwrap().id
}

fn bus(c: &mut ProjectController, kind: BusKind) -> StripId {
    apply(
        c,
        ProjectOp::AddBus {
            name: "bus".into(),
            kind,
        },
    );
    c.live()
        .routing
        .buses
        .values()
        .filter(|b| b.kind == kind)
        .max_by_key(|b| b.id)
        .unwrap()
        .strip
}

fn port(p: &Project, strip: StripId, direction: PortDirection) -> SemanticPortId {
    p.routing.strips[&strip]
        .port_ids
        .iter()
        .copied()
        .find(|id| p.routing.ports[id].direction == direction)
        .unwrap()
}

fn connect(c: &mut ProjectController, from: StripId, to: StripId) -> RoutingConnectionId {
    let source = port(c.live(), from, PortDirection::Output);
    let destination = port(c.live(), to, PortDirection::Input);
    apply(
        c,
        ProjectOp::AddConnection {
            source,
            destination,
            kind: ConnectionKind::Main,
            channel_map: None,
        },
    );
    *c.live().routing.connections.keys().next_back().unwrap()
}

fn send(c: &mut ProjectController, from: StripId, to: StripId, tap: SendTap) -> SendId {
    let source = port(c.live(), from, PortDirection::Output);
    let destination = port(c.live(), to, PortDirection::Input);
    apply(
        c,
        ProjectOp::AddSend {
            source,
            destination,
            tap,
            gain_target: None,
        },
    );
    *c.live().routing.sends.keys().next_back().unwrap()
}

fn master(c: &ProjectController) -> StripId {
    c.live().routing.buses[&c.live().routing.master].strip
}

fn allows(c: &ProjectController, id: RoutingConnectionId) -> bool {
    let p = c.live();
    let conn = &p.routing.connections[&id];
    let from = p
        .routing
        .strip_of_port(&p.routing.ports[&conn.source])
        .unwrap();
    let to = p
        .routing
        .strip_of_port(&p.routing.ports[&conn.destination])
        .unwrap();
    p.routing
        .audible_routes(&p.control)
        .allows_connection(id, from, to)
}

fn main_edge(c: &ProjectController, from: StripId) -> RoutingConnectionId {
    let p = c.live();
    let source = port(p, from, PortDirection::Output);
    let destination = port(p, master(c), PortDirection::Input);
    p.routing
        .connections
        .values()
        .find(|conn| {
            conn.source == source
                && conn.destination == destination
                && conn.kind == ConnectionKind::Main
        })
        .unwrap()
        .id
}

fn sidechain_edge(
    c: &mut ProjectController,
    key: StripId,
    receiver: StripId,
) -> RoutingConnectionId {
    apply(
        c,
        ProjectOp::InsertProcessor {
            strip_id: receiver,
            index: 0,
            name: "keyed".into(),
            binding: ProcessorBinding::Resolved(PluginRef {
                descriptor: "fixture".into(),
                version: "1".into(),
                capability_revision: 1,
            }),
            sidechain_input: true,
        },
    );
    let proc_id = c.live().routing.chains[&c.live().routing.strips[&receiver].chain].processors[0];
    let sidechain = c
        .live()
        .routing
        .ports
        .values()
        .find(|p| p.owner == PortOwner::Processor(proc_id) && p.role == PortRole::Sidechain)
        .unwrap()
        .id;
    let source = port(c.live(), key, PortDirection::Output);
    apply(
        c,
        ProjectOp::AddConnection {
            source,
            destination: sidechain,
            kind: ConnectionKind::Sidechain,
            channel_map: None,
        },
    );
    c.live()
        .routing
        .connections
        .values()
        .find(|conn| conn.source == source && conn.destination == sidechain)
        .unwrap()
        .id
}

#[test]
fn safe_sidechain_supplies_only_the_key_not_dry_or_wet() {
    let mut c = controller();
    let solo = track(&mut c);
    let key = track(&mut c);
    let safe = track(&mut c);
    let ret = bus(&mut c, BusKind::Return);
    let m = master(&c);
    let ret_out = connect(&mut c, ret, m);
    let unrelated = send(&mut c, key, ret, SendTap::PostFader);
    let key_edge = sidechain_edge(&mut c, key, safe);
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: solo,
            soloed: true,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: safe,
            solo_safe: true,
        },
    );
    assert!(allows(&c, main_edge(&c, solo)));
    assert!(allows(&c, main_edge(&c, safe)));
    assert!(allows(&c, key_edge));
    assert!(!allows(&c, main_edge(&c, key)));
    assert!(!allows(&c, c.live().routing.sends[&unrelated].connection));
    assert!(!allows(&c, ret_out));
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: key,
            muted: true,
        },
    );
    assert!(!allows(&c, key_edge));
    assert!(allows(&c, main_edge(&c, safe)));
    assert!(!allows(&c, main_edge(&c, key)));
}

#[test]
fn safe_key_source_does_not_solo_its_unselected_sidechain_receiver() {
    let mut c = controller();
    let solo = track(&mut c);
    let safe = track(&mut c);
    let other = track(&mut c);
    let ret = bus(&mut c, BusKind::Return);
    let m = master(&c);
    let ret_out = connect(&mut c, ret, m);
    let safe_send = send(&mut c, safe, ret, SendTap::PostFader);
    let other_send = send(&mut c, other, ret, SendTap::PostFader);
    let safe_send = c.live().routing.sends[&safe_send].connection;
    let other_send = c.live().routing.sends[&other_send].connection;
    let key_edge = sidechain_edge(&mut c, safe, other);
    assert!(allows(&c, key_edge));
    assert!(allows(&c, main_edge(&c, other)));
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: solo,
            soloed: true,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: safe,
            solo_safe: true,
        },
    );
    // Safe can supply its own audible paths, but it cannot turn another
    // track's dry or wet output on via a sidechain key connection.
    assert!(allows(&c, main_edge(&c, solo)));
    assert!(allows(&c, main_edge(&c, safe)));
    assert!(allows(&c, safe_send));
    assert!(allows(&c, ret_out));
    assert!(!allows(&c, key_edge));
    assert!(!allows(&c, main_edge(&c, other)));
    assert!(!allows(&c, other_send));
    // Explicitly selecting the receiver admits its required key again.
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: other,
            soloed: true,
        },
    );
    assert!(allows(&c, key_edge));
    assert!(allows(&c, main_edge(&c, other)));
    assert!(allows(&c, other_send));
}

#[test]
fn safe_only_track_relay_is_explicitly_unqualified_until_local_sources_are_separated() {
    let mut c = controller();
    let solo = track(&mut c);
    let safe = track(&mut c);
    let receiver = track(&mut c);
    let relay = connect(&mut c, safe, receiver);
    let marker = |c: &ProjectController| {
        c.live()
            .routing
            .audible_routes(&c.live().control)
            .unsupported_safe_relay()
    };
    assert!(allows(&c, relay));
    assert_eq!(marker(&c), None);
    apply(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: safe,
            solo_safe: true,
        },
    );
    // The authored policy alone does not change an ordinary un-soloed mix.
    assert_eq!(marker(&c), None);
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: solo,
            soloed: true,
        },
    );
    assert_eq!(marker(&c), Some(receiver));
    // The normal explicit-solo contract still admits a selected receiver.
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: receiver,
            soloed: true,
        },
    );
    assert_eq!(marker(&c), None);
    assert!(c.undo().unwrap());
    assert_eq!(marker(&c), Some(receiver));
    apply(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: receiver,
            solo_safe: true,
        },
    );
    assert_eq!(marker(&c), None);
}

#[test]
fn muted_bus_receives_only_for_its_explicit_pre_exception() {
    let mut c = controller();
    let input = track(&mut c);
    let group = bus(&mut c, BusKind::Group);
    let ret = bus(&mut c, BusKind::Return);
    let m = master(&c);
    let feed = connect(&mut c, input, group);
    let group_dry = connect(&mut c, group, m);
    let ret_dry = connect(&mut c, ret, m);
    let pre = send(&mut c, group, ret, SendTap::PreFader);
    let post = send(&mut c, group, ret, SendTap::PostFader);
    let pre_edge = c.live().routing.sends[&pre].connection;
    let post_edge = c.live().routing.sends[&post].connection;
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: group,
            muted: true,
        },
    );
    assert!(!allows(&c, feed));
    apply(
        &mut c,
        ProjectOp::SetSendMuteFollow {
            send_id: pre,
            mute_follow: SendMuteFollow::IgnoreSourceMute,
        },
    );
    assert!(allows(&c, feed));
    assert!(allows(&c, pre_edge));
    assert!(allows(&c, ret_dry));
    assert!(!allows(&c, group_dry));
    assert!(!allows(&c, post_edge));
    apply(
        &mut c,
        ProjectOp::SetStripMute {
            strip_id: ret,
            muted: true,
        },
    );
    assert!(!allows(&c, feed));
    assert!(!allows(&c, pre_edge));
    assert!(!allows(&c, ret_dry));
}

fn stored_version(c: &ProjectController, version: u32, project: Project) -> InMemoryStore {
    let mut store = InMemoryStore::new();
    let payload = SnapshotEnvelope {
        schema_version: version,
        project_id: project.project_id,
        revision: c.live_revision(),
        project,
    };
    store
        .save(
            "policy",
            c.live_revision(),
            &serde_json::to_vec(&payload).unwrap(),
        )
        .unwrap();
    store
}

#[test]
fn old_envelopes_keep_defaults_and_reject_future_policy_authority() {
    let mut c = controller();
    let s = track(&mut c);
    let m = master(&c);
    let pre = send(&mut c, s, m, SendTap::PreFader);
    let base = c.live().clone();
    let serialized = serde_json::to_value(&base).unwrap();
    assert!(!serialized.to_string().contains("solo_safe"));
    assert!(!serialized.to_string().contains("mute_follow"));
    assert_eq!(SCHEMA_VERSION, 34);

    for version in [24, 26, 27] {
        let mut old = base.clone();
        if version == 24 {
            old.routing.solo_policy = SoloRoutingPolicy::LegacyStripSet;
        }
        let store = stored_version(&c, version, old.clone());
        let mut reopened = controller();
        reopened.load(&store).unwrap();
        assert_eq!(reopened.live(), &old);
        assert_eq!(
            routing_fingerprint(reopened.live()),
            routing_fingerprint(&old)
        );
        if version == 24 {
            let revision = reopened.live_revision();
            for op in [
                ProjectOp::SetStripSoloSafe {
                    strip_id: s,
                    solo_safe: true,
                },
                ProjectOp::SetSendMuteFollow {
                    send_id: pre,
                    mute_follow: SendMuteFollow::IgnoreSourceMute,
                },
            ] {
                assert!(
                    reopened
                        .apply(Command {
                            expected_revision: revision,
                            op
                        })
                        .is_err()
                );
                assert_eq!(reopened.live_revision(), revision);
                assert_eq!(reopened.live(), &old);
            }
        }
        // An old-version label cannot authorize a new field.
        let revision = reopened.live_revision();
        old.routing.strips.get_mut(&s).unwrap().solo_safe = true;
        let forged = stored_version(&c, version, old);
        let before = reopened.live().clone();
        assert!(reopened.load(&forged).is_err());
        assert_eq!(reopened.live_revision(), revision);
        assert_eq!(reopened.live(), &before);
    }

    apply(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: s,
            solo_safe: true,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetSendMuteFollow {
            send_id: pre,
            mute_follow: SendMuteFollow::IgnoreSourceMute,
        },
    );
    let configured = c.live().clone();
    assert_ne!(routing_fingerprint(&configured), routing_fingerprint(&base));
    let current = stored_version(&c, SCHEMA_VERSION, configured.clone());
    let mut reopened = controller();
    reopened.load(&current).unwrap();
    assert_eq!(reopened.live(), &configured);
    let mut forged = configured;
    forged.routing.sends.get_mut(&pre).unwrap().tap = SendTap::PostFader;
    assert!(forged.validate_references().is_err());
    assert!(serde_json::from_str::<SendMuteFollow>("\"unknown\"").is_err());
}

#[test]
fn routing_policy_uses_revision_generation_and_ordered_atomic_edits() {
    let mut c = controller();
    let s = track(&mut c);
    let m = master(&c);
    let pre = send(&mut c, s, m, SendTap::PreFader);
    let before = c.live().clone();
    let revision = c.live_revision();
    let capability_generation = port_capability_generation(c.live());
    let edit = |expected_port_capability_generation, edits| ProjectOp::Routing {
        intent: RoutingEditIntent {
            operation_id: "policy".into(),
            expected_port_capability_generation,
            edits,
            approved_conversion: ExplicitConversionPolicy::None,
        },
    };
    let solo = RoutingEdit::SetSoloSafe {
        strip: StripRef::Existing(s),
        solo_safe: true,
    };
    let ignore = RoutingEdit::SetSendMuteFollow {
        send: SendRef::Existing(pre),
        mute_follow: SendMuteFollow::IgnoreSourceMute,
    };
    let post = RoutingEdit::SetSendTap {
        send: SendRef::Existing(pre),
        tap: SendTap::PostFader,
    };
    let bad = c.apply(Command {
        expected_revision: revision,
        op: edit(capability_generation.wrapping_add(1), vec![solo.clone()]),
    });
    assert!(bad.is_err());
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), revision);
    let bad = c.apply(Command {
        expected_revision: revision,
        op: edit(
            capability_generation,
            vec![solo.clone(), ignore.clone(), post.clone()],
        ),
    });
    assert!(
        bad.is_err(),
        "post-fader cannot silently disable an authored exception"
    );
    assert_eq!(c.live(), &before);
    assert_eq!(c.live_revision(), revision);
    c.apply(Command {
        expected_revision: revision,
        op: edit(capability_generation, vec![solo, ignore]),
    })
    .unwrap();
    assert_eq!(c.live_revision().0, revision.0 + 1);
    assert!(matches!(
        c.apply(Command {
            expected_revision: revision,
            op: edit(capability_generation, vec![post]),
        }),
        Err(Error::StaleRevision { .. })
    ));
    assert!(c.undo().unwrap());
    assert_eq!(c.live(), &before);
}

#[test]
fn old_captured_branch_keeps_identity_and_defaults() {
    use synvelis_project::snapshot::ContentDigest;
    use synvelis_project::variant::{
        BranchContentRef, BranchContentStore, BranchRevision, InMemoryBranchContentStore,
        StripDomainMask, StripField, VariantScope, decode_candidate, scope_digest,
    };
    let mut c = controller();
    let s = track(&mut c);
    let m = master(&c);
    send(&mut c, s, m, SendTap::PreFader);
    let base = c.live().clone();
    let scope = VariantScope::StripFields {
        strip: s,
        fields: StripDomainMask([StripField::Fader].into_iter().collect()),
    };
    for version in [24, 26, 27] {
        let mut old = base.clone();
        if version == 24 {
            old.routing.solo_policy = SoloRoutingPolicy::LegacyStripSet;
        }
        let original = serde_json::to_vec(&old).unwrap();
        let digest = ContentDigest::sha256(&original);
        let fingerprint = scope_digest(&old, &scope).unwrap();
        let reference = BranchContentRef::Captured {
            revision: BranchRevision(1),
            payload_digest: digest,
            scope_digest: fingerprint,
            schema_version: version,
        };
        let mut store = InMemoryBranchContentStore::default();
        store.put(&digest, &original).unwrap();
        let decoded = decode_candidate(&store, &reference).unwrap();
        assert_eq!(decoded, old);
        assert_eq!(scope_digest(&decoded, &scope).unwrap(), fingerprint);
        assert_eq!(store.get(&digest).unwrap().unwrap(), original);
        assert_eq!(store.len(), 1);
    }
}

#[test]
fn safe_relay_has_separate_local_source_authority_for_every_track() {
    let mut c = controller();
    let solo = track(&mut c);
    let safe = track(&mut c);
    let first = track(&mut c);
    let second = track(&mut c);
    let a = connect(&mut c, safe, first);
    let b = connect(&mut c, first, second);
    apply(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: safe,
            solo_safe: true,
        },
    );
    apply(
        &mut c,
        ProjectOp::SetStripSolo {
            strip_id: solo,
            soloed: true,
        },
    );
    let routes = c.live().routing.audible_routes(&c.live().control);
    assert_eq!(
        routes.safe_relay_candidates().collect::<Vec<_>>(),
        vec![first, second]
    );
    assert!(routes.relay_local_sources_excluded(first));
    assert!(routes.relay_local_sources_excluded(second));
    assert!(!routes.relay_local_sources_excluded(solo));
    assert!(!routes.relay_local_sources_excluded(safe));
    assert!(allows(&c, a));
    assert!(allows(&c, b));

    // The first relay also supplies an explicitly selected destination.
    // Its own source cannot be silenced globally without losing that path.
    let explicit = connect(&mut c, first, solo);
    let routes = c.live().routing.audible_routes(&c.live().control);
    assert!(routes.safe_relay_candidates().any(|strip| strip == first));
    assert!(!routes.relay_local_sources_excluded(first));
    assert!(routes.relay_local_sources_excluded(second));
    assert!(allows(&c, explicit));
    assert!(c.undo().unwrap());

    // A needed key gives the same local-authority conflict without making
    // the first relay's independent Main/Send paths a key permission.
    let key_target = track(&mut c);
    apply(
        &mut c,
        ProjectOp::SetStripSoloSafe {
            strip_id: key_target,
            solo_safe: true,
        },
    );
    let key = sidechain_edge(&mut c, first, key_target);
    let routes = c.live().routing.audible_routes(&c.live().control);
    assert!(routes.safe_relay_candidates().any(|strip| strip == first));
    assert!(!routes.relay_local_sources_excluded(first));
    assert!(routes.relay_local_sources_excluded(second));
    assert!(allows(&c, key));
}
