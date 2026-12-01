//! TIM-03 measurement lineage and certification policy.

use ruviform_media_core::{BlockContract, InBlockTransportSupport, ScheduleBudget};
use synvelis_player::{
    BoundaryDeclaration, CapabilityAbi, CapabilityCell, CapabilityCoverage, CapabilityMatrix,
    CapabilityMeasurement, CapabilityScope, ExecutionMode, MeasurementProvenance,
    ProcessBoundaryError, ProcessCapability, TimingPrecision, UnsupportedBoundary,
};

fn measured_cell(coverage: CapabilityCoverage) -> CapabilityCell {
    CapabilityCell {
        scope: CapabilityScope {
            plugin_id: "gain-id".into(),
            plugin_name: "test_gain".into(),
            plugin_version: "0.1.0".into(),
            abi: CapabilityAbi::Clap,
            os: "windows".into(),
            arch: "x86_64".into(),
            backend: "production-l1".into(),
            sample_rate: 48_000,
            window_frames: 256,
            block_frames: 256,
            coverage,
            fixture_sha256: "a".repeat(64),
            runner_sha256: "b".repeat(64),
        },
        measurement: CapabilityMeasurement::Pass(Box::new(MeasurementProvenance {
            fixture_id: "rf630.test_gain".into(),
            fixture_path: "/build/test_gain.clap".into(),
            staged_fixture_path: "/staged/test_gain.clap".into(),
            staged_fixture_sha256: "a".repeat(64),
            runner_path: "/staged/runner".into(),
            oracle_id: "consumer.gain-step.v1".into(),
            oracle_input_sha256: "c".repeat(64),
            observation_sha256: "d".repeat(64),
            base_revision: "e".repeat(40),
            head_revision: "f".repeat(40),
            ruviform_revision: "1".repeat(40),
            production_seam: "compose_routing_engine_with_out_of_process_and_boundaries".into(),
            command: "mise run test-tim03-capability-matrix".into(),
        })),
    }
}

fn offline(
    declaration: &BoundaryDeclaration,
) -> Result<synvelis_player::AttachDelivery, ProcessBoundaryError> {
    let contract = BlockContract::new(1, 256, declaration.in_block);
    ProcessCapability::new(contract, declaration.precision).attach_delivery(
        ExecutionMode::OfflineExact,
        declaration.consent,
        declaration.budget,
    )
}

fn declaration(
    matrix: &CapabilityMatrix,
    scope: &CapabilityScope,
    adapter: InBlockTransportSupport,
) -> BoundaryDeclaration {
    BoundaryDeclaration::from_matrix(
        matrix,
        scope,
        adapter,
        ScheduleBudget::new(64, 256, 16, 4096),
    )
}

#[test]
fn exact_coverage_and_adapter_attestation_are_independent() {
    use CapabilityCoverage::{InBlockTransport, SingleAutomationOffset};
    use InBlockTransportSupport::{Unknown, Verified};

    let mut matrix = CapabilityMatrix::default();
    for (coverage, adapter, expected) in [
        (InBlockTransport, Unknown, TimingPrecision::Unknown),
        (
            InBlockTransport,
            InBlockTransportSupport::Declared,
            TimingPrecision::Unknown,
        ),
        (
            InBlockTransport,
            Verified,
            TimingPrecision::ExactWithinVerifiedCapability,
        ),
        (
            SingleAutomationOffset(100),
            Unknown,
            TimingPrecision::FrameAccurateEvents,
        ),
        (
            SingleAutomationOffset(100),
            Verified,
            TimingPrecision::FrameAccurateEvents,
        ),
        (
            SingleAutomationOffset(0),
            Verified,
            TimingPrecision::BlockBoundaryOnly,
        ),
        (
            SingleAutomationOffset(256),
            Verified,
            TimingPrecision::Unknown,
        ),
    ] {
        let cell = measured_cell(coverage);
        let scope = cell.scope.clone();
        matrix.record(cell);
        let claim = declaration(&matrix, &scope, adapter);
        assert_eq!(claim.precision, expected);
        assert!(claim.consent.is_none());
        assert_eq!(offline(&claim).is_ok(), expected.certified_exact());
    }
}

#[test]
fn no_scope_widening_or_promotion_of_nonpassing_measurements() {
    let mut cell = measured_cell(CapabilityCoverage::SingleAutomationOffset(100));
    let scope = cell.scope.clone();
    let mut matrix = CapabilityMatrix::default();
    let verified = InBlockTransportSupport::Verified;
    matrix.record(cell.clone());
    assert!(offline(&declaration(&matrix, &scope, verified)).is_ok());

    let mut other = scope.clone();
    other.coverage = CapabilityCoverage::SingleAutomationOffset(101);
    assert_eq!(
        declaration(&matrix, &other, verified).precision,
        TimingPrecision::Unknown
    );
    let mut other = scope.clone();
    other.fixture_sha256 = "0".repeat(64);
    assert_eq!(
        declaration(&matrix, &other, verified).precision,
        TimingPrecision::Unknown
    );

    for (result, expected) in [
        (CapabilityMeasurement::Unknown, TimingPrecision::Unknown),
        (
            CapabilityMeasurement::NotRun("no environment".into()),
            TimingPrecision::Unknown,
        ),
        (
            CapabilityMeasurement::Fail("bad PCM".into()),
            TimingPrecision::Unknown,
        ),
        (
            CapabilityMeasurement::Unsupported {
                boundary: UnsupportedBoundary::Product,
                reason: "the project represents one scalar per target".into(),
            },
            TimingPrecision::Unsupported,
        ),
    ] {
        cell.measurement = result.clone();
        matrix.record(cell.clone());
        assert_eq!(matrix.cell(&scope).unwrap().measurement, result);
        let claim = declaration(&matrix, &scope, verified);
        assert_eq!(claim.precision, expected);
        assert!(offline(&claim).is_err());
    }
}

#[test]
fn measurement_requires_artifact_and_oracle_lineage_not_a_runtime_pin() {
    for invalidate in [
        (|p: &mut MeasurementProvenance| p.runner_path.clear()) as fn(&mut MeasurementProvenance),
        |p| p.staged_fixture_sha256 = "0".repeat(64),
        |p| p.oracle_id.clear(),
        |p| p.oracle_input_sha256.clear(),
        |p| p.observation_sha256.clear(),
    ] {
        let mut cell = measured_cell(CapabilityCoverage::SingleAutomationOffset(100));
        let CapabilityMeasurement::Pass(evidence) = &mut cell.measurement else {
            unreachable!()
        };
        invalidate(evidence);
        let mut matrix = CapabilityMatrix::default();
        let scope = cell.scope.clone();
        matrix.record(cell);
        assert!(matches!(
            matrix.cell(&scope).unwrap().measurement,
            CapabilityMeasurement::Fail(_)
        ));
        let claim = declaration(&matrix, &scope, InBlockTransportSupport::Verified);
        assert_eq!(claim.precision, TimingPrecision::Unknown);
        assert!(matches!(
            offline(&claim),
            Err(ProcessBoundaryError::OfflineUncertified {
                precision: TimingPrecision::Unknown
            })
        ));
    }
}
