//! Full declared plugin port geometry must be part of the existing
//! qualification contract, not just a matching label and signal domain.
use super::*;

fn assert_layout_refused(
    snap: &ResolvedGraphSnapshot,
    advertised: Vec<DeclaredPort>,
    missing: Vec<DeclaredPort>,
    extra: Vec<DeclaredPort>,
) {
    let plugin = snap.nodes[&RcpNodeId(2)].plugin.as_ref().unwrap();
    let env = PluginEnvironment {
        advertised_ports: Some(advertised),
        ..env_live("instr")
    };
    let caps = caps(vec![("instr", env), ("rev", env_live("rev"))]);
    let expected = PluginVerdict::PortLayoutMismatch { missing, extra };
    let actual = verify_plugin(plugin, &caps);
    let selection = ExecutionSelector::select(
        snap,
        &ExecutionIntent::MainPlayback,
        &caps,
        &RenderCandidateIndex::default(),
    );
    assert_eq!(
        actual, expected,
        "full declared port contract must not verify Live"
    );
    assert_eq!(selection.receipt.plugin_verdicts[&RcpNodeId(2)], expected);
    assert_eq!(selection.verdict, SelectionVerdict::Blocked);
    assert!(selection.substitutions.is_empty());
}

#[test]
fn exact_port_contract_rejects_same_label_incompatible_audio_geometry() {
    let snap = chain_snapshot();
    let declared = declared_layout();
    for format in [
        PortFormat::Audio(AudioFormat {
            sample_rate: SampleRate::new(48_000).unwrap(),
            layout: ChannelLayout::Mono,
            sample_format: SampleFormat::F32,
        }),
        PortFormat::Audio(AudioFormat {
            sample_rate: SampleRate::new(44_100).unwrap(),
            layout: ChannelLayout::Stereo,
            sample_format: SampleFormat::F32,
        }),
        PortFormat::Audio(AudioFormat {
            sample_rate: SampleRate::new(48_000).unwrap(),
            layout: ChannelLayout::Stereo,
            sample_format: SampleFormat::F64,
        }),
    ] {
        let mut advertised = declared.clone();
        advertised[1].format = format;
        let actual_port = advertised[1].clone();
        assert_layout_refused(
            &snap,
            advertised,
            vec![declared[1].clone()],
            vec![actual_port],
        );
    }
}

#[test]
fn exact_port_contract_reports_unmatched_multiplicity_without_set_collapse() {
    let snap = chain_snapshot();
    let declared = declared_layout();
    let mut advertised = declared.clone();
    advertised.push(declared[0].clone());
    assert_layout_refused(&snap, advertised, Vec::new(), vec![declared[0].clone()]);

    let mut repeated = snap;
    repeated
        .nodes
        .get_mut(&RcpNodeId(2))
        .unwrap()
        .plugin
        .as_mut()
        .unwrap()
        .declared_ports
        .push(declared[0].clone());
    repeated.structure_digest = repeated.compute_structure_digest();
    assert_layout_refused(
        &repeated,
        declared.clone(),
        vec![declared[0].clone()],
        Vec::new(),
    );
}

#[test]
fn exact_port_contract_accepts_equal_multiset_in_other_order() {
    let snap = chain_snapshot();
    let plugin = snap.nodes[&RcpNodeId(2)].plugin.as_ref().unwrap();
    let mut reordered = declared_layout();
    reordered.reverse();
    let c = caps(vec![
        (
            "instr",
            PluginEnvironment {
                advertised_ports: Some(reordered),
                ..env_live("instr")
            },
        ),
        ("rev", env_live("rev")),
    ]);
    assert_eq!(verify_plugin(plugin, &c), PluginVerdict::Live);
    let selection = ExecutionSelector::select(
        &snap,
        &ExecutionIntent::MainPlayback,
        &c,
        &RenderCandidateIndex::default(),
    );
    assert_eq!(selection.verdict, SelectionVerdict::Exact);
    assert!(selection.substitutions.is_empty());
}
