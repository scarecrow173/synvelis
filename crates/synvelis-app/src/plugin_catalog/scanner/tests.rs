use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ruviform_plugin_core::{AdapterIdentity, ArtifactSha256, OwnedPluginDescriptor, sha256_hex};
use ruviform_plugin_host::{ArtifactScanError, ArtifactScanReport};

use super::{ApprovedScanGrant, ScanWorkError};
use crate::plugin_catalog::{
    CatalogError, PluginCatalog, ScanAdapters, ScanObservation, ScanStatus, ScanTicket,
};
use crate::plugin_registry::{ExplicitPluginArtifact, PluginArtifactFormat};

const FIXTURE_BYTES: &[u8] = b"catalog-plan-test data only; not a module";
const ABI: PluginArtifactFormat = PluginArtifactFormat::Vst3;
const WAIT: Duration = Duration::from_secs(30);
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Case {
    root: PathBuf,
    artifact: PathBuf,
    runner: PathBuf,
}

impl Case {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "svelis-catalog-worker-{}-{nonce}-{serial}",
            std::process::id(),
        ));
        std::fs::create_dir(&root).unwrap();
        let artifact = root.join("selected-only.bin");
        std::fs::write(&artifact, FIXTURE_BYTES).unwrap();
        // Intentional absence: mock tests never load binaries. The one
        // non-mock preflight proves that a missing runner is reported.
        let runner = root.join("absent-runner");
        Self {
            root,
            artifact,
            runner,
        }
    }

    fn grant(&self) -> ApprovedScanGrant {
        ApprovedScanGrant::new(
            ABI,
            self.artifact.clone(),
            digest(FIXTURE_BYTES),
            self.runner.clone(),
            digest(b"configured runner"),
        )
        .unwrap()
    }

    fn ticket(&self, catalog: &mut PluginCatalog) -> ScanTicket {
        let now = Instant::now();
        catalog
            .begin(
                vec![ExplicitPluginArtifact {
                    format: ABI,
                    path: self.artifact.clone(),
                }],
                &ScanAdapters {
                    vst3: Some(self.grant().adapter_revision()),
                    clap: None,
                },
                now,
                now + WAIT,
            )
            .unwrap()
            .remove(0)
    }

    fn report(descriptors: Vec<OwnedPluginDescriptor>) -> ArtifactScanReport {
        ArtifactScanReport {
            adapter_identity: AdapterIdentity::new(ABI.as_str()).unwrap(),
            artifact_sha256: digest(FIXTURE_BYTES),
            runner_sha256: digest(b"configured runner"),
            descriptors,
        }
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn digest(bytes: &[u8]) -> ArtifactSha256 {
    ArtifactSha256::new(sha256_hex(bytes)).unwrap()
}

fn row(id: &str, name: &str) -> OwnedPluginDescriptor {
    OwnedPluginDescriptor {
        id: id.to_owned(),
        name: name.to_owned(),
        vendor: "test only".to_owned(),
        version: "1".to_owned(),
        features: Vec::new(),
    }
}

#[test]
fn grant_matches_one_exact_pending_ticket_and_does_not_spawn_or_publish() {
    let case = Case::new();
    let mut catalog = PluginCatalog::default();
    let ticket = case.ticket(&mut catalog);
    let wrong = ApprovedScanGrant::new(
        ABI,
        case.artifact.clone(),
        digest(b"different fixture"),
        case.runner.clone(),
        digest(b"configured runner"),
    )
    .unwrap();
    assert!(matches!(
        catalog.prepare_isolated_scan(&ticket, wrong),
        Err(ScanWorkError::InvalidGrant)
    ));

    let prepared = catalog
        .prepare_isolated_scan(&ticket, case.grant())
        .unwrap();
    assert!(matches!(
        catalog.prepare_isolated_scan(&ticket, case.grant()),
        Err(ScanWorkError::AlreadyReserved)
    ));
    assert_eq!(catalog.entries(), []);
    assert_eq!(catalog.status(&ticket), Some(&ScanStatus::Pending));
    let expected = prepared.deadline;
    let complete = prepared.run_using(&AtomicBool::new(false), |path, sha, launch, deadline, _| {
        assert_eq!(path, case.runner.as_path());
        assert_eq!(sha, &digest(b"configured runner"));
        assert_eq!(launch.artifact_path(), case.artifact.as_path());
        assert_eq!(launch.artifact_sha256(), &digest(FIXTURE_BYTES));
        assert_eq!(launch.adapter_identity().as_str(), ABI.as_str());
        assert_eq!(deadline, expected);
        Ok(Case::report(vec![
            row("gain", "Test gain"),
            row("edit", "Test editor"),
        ]))
    });
    assert_eq!(complete.ticket, ticket);
    assert!(
        matches!(complete.outcome, Ok(ScanObservation::Verified { descriptors, .. }) if descriptors.len() == 2)
    );
    assert_eq!(catalog.entries(), []);
    assert_eq!(catalog.status(&ticket), Some(&ScanStatus::Pending));
}

#[test]
fn expired_or_cancelled_work_never_calls_the_scanner() {
    let case = Case::new();
    let mut catalog = PluginCatalog::default();
    let ticket = case.ticket(&mut catalog);
    let prepared = catalog
        .prepare_isolated_scan(&ticket, case.grant())
        .unwrap();
    let complete = prepared.run_using(&AtomicBool::new(true), |_, _, _, _, _| {
        panic!("pre-cancelled must not call the scanner");
    });
    assert!(matches!(
        complete.outcome,
        Err(ScanWorkError::Scanner(ArtifactScanError::Cancelled))
    ));

    let ticket = case.ticket(&mut catalog);
    let mut prepared = catalog
        .prepare_isolated_scan(&ticket, case.grant())
        .unwrap();
    prepared.deadline = Instant::now();
    let complete = prepared.run_using(&AtomicBool::new(false), |_, _, _, _, _| {
        panic!("expired work must not call the scanner");
    });
    assert!(matches!(
        complete.outcome,
        Err(ScanWorkError::Scanner(ArtifactScanError::TimedOut))
    ));
    assert_eq!(catalog.entries(), []);
}

#[test]
fn stale_ticket_and_cancelled_completion_cannot_publish() {
    let case = Case::new();
    let mut catalog = PluginCatalog::default();
    let retired = case.ticket(&mut catalog);
    let ticket = case.ticket(&mut catalog);
    assert!(matches!(
        catalog.prepare_isolated_scan(&retired, case.grant()),
        Err(ScanWorkError::StaleTicket)
    ));

    let prepared = catalog
        .prepare_isolated_scan(&ticket, case.grant())
        .unwrap();
    let complete = prepared.run_using(&AtomicBool::new(false), |_, _, _, _, _| {
        Ok(Case::report(vec![row("gain", "Test gain")]))
    });
    let observation = complete.outcome.unwrap();
    catalog.cancel(ticket.generation()).unwrap();
    assert_eq!(
        catalog.complete(&complete.ticket, observation, Instant::now()),
        Err(CatalogError::Stale)
    );
    assert_eq!(catalog.entries(), []);
}

#[test]
fn cancellation_during_the_effect_discards_even_a_valid_reply() {
    let case = Case::new();
    let mut catalog = PluginCatalog::default();
    let ticket = case.ticket(&mut catalog);
    let prepared = catalog
        .prepare_isolated_scan(&ticket, case.grant())
        .unwrap();
    let cancel = AtomicBool::new(false);
    let complete = prepared.run_using(&cancel, |_, _, _, _, flag| {
        flag.store(true, Ordering::Release);
        Ok(Case::report(vec![row("gain", "Test gain")]))
    });
    assert!(matches!(
        complete.outcome,
        Err(ScanWorkError::Scanner(ArtifactScanError::Cancelled))
    ));
    assert_eq!(catalog.entries(), []);
}

#[test]
fn rejects_every_wrong_provenance_and_duplicate_descriptor_case() {
    let case = Case::new();
    for wrong in ["artifact", "runner", "abi", "duplicate"] {
        let mut catalog = PluginCatalog::default();
        let ticket = case.ticket(&mut catalog);
        let prepared = catalog
            .prepare_isolated_scan(&ticket, case.grant())
            .unwrap();
        let complete = prepared.run_using(&AtomicBool::new(false), |_, _, _, _, _| {
            let mut report = Case::report(vec![row("gain", "Test gain")]);
            match wrong {
                "artifact" => report.artifact_sha256 = digest(b"wrong artifact"),
                "runner" => report.runner_sha256 = digest(b"wrong runner"),
                "abi" => report.adapter_identity = AdapterIdentity::new("clap").unwrap(),
                "duplicate" => report
                    .descriptors
                    .push(row("gain", "Not the same class metadata")),
                _ => unreachable!(),
            }
            Ok(report)
        });
        let expected = if wrong == "duplicate" {
            ScanWorkError::DescriptorMismatch
        } else {
            ScanWorkError::ProvenanceMismatch
        };
        assert_eq!(complete.outcome.unwrap_err(), expected, "{wrong}");
        assert_eq!(catalog.entries(), []);
    }
}

#[test]
fn the_same_confirmed_content_key_allows_reordering_but_not_metadata_changes() {
    let case = Case::new();
    let mut catalog = PluginCatalog::default();
    let ticket = case.ticket(&mut catalog);
    let first = row("gain", "Test gain");
    let second = row("edit", "Test editor");
    catalog
        .complete(
            &ticket,
            ScanObservation::Verified {
                digest: digest(FIXTURE_BYTES),
                adapter_rev: case.grant().adapter_revision(),
                descriptors: vec![first.clone(), second.clone()],
            },
            Instant::now(),
        )
        .unwrap();
    catalog.confirm(ticket.generation()).unwrap();

    let original_entries = catalog.entries().to_vec();
    for (changed, one) in [
        (false, first),
        (true, row("gain", "Conflicting description")),
    ] {
        let ticket = case.ticket(&mut catalog);
        let prepared = catalog
            .prepare_isolated_scan(&ticket, case.grant())
            .unwrap();
        let complete = prepared.run_using(&AtomicBool::new(false), |_, _, _, _, _| {
            Ok(Case::report(vec![second.clone(), one]))
        });
        if changed {
            assert_eq!(
                complete.outcome.unwrap_err(),
                ScanWorkError::DescriptorMismatch
            );
        } else {
            assert!(matches!(
                complete.outcome,
                Ok(ScanObservation::Verified { .. })
            ));
        }
        assert_eq!(catalog.entries(), original_entries.as_slice());
    }
}

#[test]
fn actual_rf_preflight_marks_missing_runner_unavailable_without_a_fixture_launch() {
    let case = Case::new();
    let mut catalog = PluginCatalog::default();
    let ticket = case.ticket(&mut catalog);
    let prepared = catalog
        .prepare_isolated_scan(&ticket, case.grant())
        .unwrap();
    assert!(!case.runner.exists());
    let complete = prepared.run(&AtomicBool::new(false));
    assert!(matches!(
        complete.outcome,
        Err(ScanWorkError::Scanner(ArtifactScanError::Unavailable))
    ));
    assert_eq!(catalog.entries(), []);
}

#[cfg(target_os = "linux")]
mod controlled_linux {
    use super::{
        ApprovedScanGrant, ArtifactSha256, AtomicBool, Duration, ExplicitPluginArtifact, Instant,
        PathBuf, PluginArtifactFormat, PluginCatalog, ScanAdapters, ScanObservation, ScanStatus,
    };

    fn proof_path(variable: &str, name: &str) -> PathBuf {
        let raw = std::env::var_os(variable).unwrap_or_else(|| panic!("missing {variable}"));
        let path = PathBuf::from(raw).canonicalize().unwrap();
        assert_eq!(
            path.file_name().and_then(std::ffi::OsStr::to_str),
            Some(name)
        );
        path
    }

    fn proof_digest(variable: &str) -> ArtifactSha256 {
        ArtifactSha256::new(
            std::env::var(variable).unwrap_or_else(|_| panic!("missing {variable}")),
        )
        .unwrap()
    }

    fn check(format: PluginArtifactFormat, gain_id: &str, gain_features: &[&str]) {
        // Opt-in only. The verifier provisions exact outputs and independent
        // hashes of the two tracked Ruviform fixture packages, not arbitrary
        // plugins, paths discovered on the host, or a fallback runner.
        let abi = format.as_str();
        let prefix = format!("SV1047_RF_{}", abi.to_ascii_uppercase());
        let module = proof_path(
            &format!("{prefix}_MODULE"),
            &format!("libruviform_plugin_test_{abi}.so"),
        );
        let runner = proof_path(
            &format!("{prefix}_RUNNER"),
            &format!("ruviform-plugin-{abi}-artifact-runner"),
        );
        let module_sha = proof_digest(&format!("{prefix}_MODULE_SHA256"));
        let runner_sha = proof_digest(&format!("{prefix}_RUNNER_SHA256"));
        let grant = ApprovedScanGrant::new(
            format,
            module.clone(),
            module_sha.clone(),
            runner,
            runner_sha,
        )
        .unwrap();
        let revision = grant.adapter_revision();
        let mut adapters = ScanAdapters::default();
        match format {
            PluginArtifactFormat::Vst3 => adapters.vst3 = Some(revision.clone()),
            PluginArtifactFormat::Clap => adapters.clap = Some(revision.clone()),
        }
        let mut catalog = PluginCatalog::default();
        let now = Instant::now();
        let mut tickets = catalog
            .begin(
                vec![ExplicitPluginArtifact {
                    format,
                    path: module,
                }],
                &adapters,
                now,
                now + Duration::from_secs(30),
            )
            .unwrap();
        let ticket = tickets.remove(0);
        let (actual_ticket, outcome) = catalog
            .prepare_isolated_scan(&ticket, grant)
            .unwrap()
            .run(&AtomicBool::new(false))
            .into_parts();
        assert_eq!(actual_ticket, ticket);
        let ScanObservation::Verified {
            digest,
            adapter_rev,
            descriptors,
        } = outcome.unwrap()
        else {
            panic!("controlled ABI fixture must have verified descriptors");
        };
        assert_eq!(digest, module_sha);
        assert_eq!(adapter_rev, revision);
        let gain = descriptors.iter().find(|row| row.id == gain_id).unwrap();
        assert_eq!(gain.name, "test_gain");
        assert_eq!(gain.vendor, "Ruviform Test");
        assert_eq!(gain.version, "0.0.0");
        assert_eq!(
            gain.features.iter().map(String::as_str).collect::<Vec<_>>(),
            gain_features
        );
        assert!(descriptors.iter().any(|row| row.name == "test_editor"));
        assert_eq!(catalog.status(&ticket), Some(&ScanStatus::Pending));
        assert_eq!(catalog.entries(), []);
    }

    #[test]
    #[ignore = "requires exact tracked Ruviform production runner and VST3 fixture build receipts"]
    fn controlled_vst3_metadata_is_unpublished() {
        check(
            PluginArtifactFormat::Vst3,
            "6d4f8a213b7c9e05f1a24c68b9d37e51",
            &["Fx"],
        );
    }

    #[test]
    #[ignore = "requires exact tracked Ruviform production runner and CLAP fixture build receipts"]
    fn controlled_clap_metadata_is_unpublished() {
        check(
            PluginArtifactFormat::Clap,
            "org.ruviform-test.clap-test-gain",
            &["audio-effect", "stereo"],
        );
    }
}

#[test]
fn pinned_selection_neither_reads_files_nor_accepts_legacy_completion() {
    let case = Case::new();
    let mut catalog = PluginCatalog::default();
    let old = case.ticket(&mut catalog);
    catalog
        .complete(
            &old,
            ScanObservation::Verified {
                digest: digest(FIXTURE_BYTES),
                adapter_rev: old.adapter_revision().to_owned(),
                descriptors: vec![row("last-good", "Last good")],
            },
            Instant::now(),
        )
        .unwrap();
    catalog.confirm(old.generation()).unwrap();

    std::fs::remove_file(&case.artifact).unwrap();
    assert!(!case.runner.exists());
    let grant = case.grant();
    let now = Instant::now();
    let mut generation = catalog
        .begin_isolated_scan(std::slice::from_ref(&grant), now, now + WAIT)
        .unwrap();
    let ticket = generation.remove(0);
    assert_eq!(ticket.generation(), old.generation() + 1);
    assert_eq!(ticket.digest(), &digest(FIXTURE_BYTES));
    assert_eq!(ticket.adapter_revision(), grant.adapter_revision());
    assert_eq!(catalog.status(&ticket), Some(&ScanStatus::Pending));
    assert_eq!(
        catalog.complete(
            &ticket,
            ScanObservation::Verified {
                digest: digest(FIXTURE_BYTES),
                adapter_rev: ticket.adapter_revision().to_owned(),
                descriptors: vec![row("new", "Never published")],
            },
            Instant::now(),
        ),
        Err(CatalogError::NotVerified),
    );
    assert_eq!(
        catalog.confirm(ticket.generation()),
        Err(CatalogError::NotVerified)
    );
    let outcome = catalog
        .prepare_isolated_scan(&ticket, grant)
        .unwrap()
        .run(&AtomicBool::new(false))
        .into_parts()
        .1;
    assert!(matches!(
        outcome,
        Err(ScanWorkError::Scanner(ArtifactScanError::Unavailable))
    ));
    assert_eq!(catalog.confirmed_generation(), Some(old.generation()));
    assert_eq!(catalog.entries()[0].descriptor.id, "last-good");
}

#[test]
fn invalid_pinned_selection_keeps_live_generation_and_wait_limit() {
    let case = Case::new();
    let mut catalog = PluginCatalog::default();
    let now = Instant::now();
    let current = catalog
        .begin_isolated_scan(&[case.grant()], now, now + WAIT)
        .unwrap()
        .remove(0);
    let second = case.root.join("selected-second.bin");
    let duplicate = [case.grant(), case.grant()];
    let conflict = [
        case.grant(),
        ApprovedScanGrant::new(
            ABI,
            second.clone(),
            digest(b"second"),
            case.runner.clone(),
            digest(b"different expected runner"),
        )
        .unwrap(),
    ];
    let runner_is_another_module = [
        case.grant(),
        ApprovedScanGrant::new(
            ABI,
            case.runner.clone(),
            digest(b"second"),
            second.clone(),
            digest(b"another runner"),
        )
        .unwrap(),
    ];
    for invalid in [&[][..], &duplicate, &conflict, &runner_is_another_module] {
        assert_eq!(
            catalog.begin_isolated_scan(invalid, now, now + WAIT),
            Err(CatalogError::InvalidSelection)
        );
        assert_eq!(catalog.status(&current), Some(&ScanStatus::Pending));
    }
    for invalid in [now, now + Duration::from_secs(61)] {
        assert_eq!(
            catalog.begin_isolated_scan(&[case.grant()], now, invalid),
            Err(CatalogError::InvalidDeadline)
        );
        assert_eq!(catalog.status(&current), Some(&ScanStatus::Pending));
    }
    let coherent = [
        case.grant(),
        ApprovedScanGrant::new(
            ABI,
            second,
            digest(b"second"),
            case.runner.clone(),
            digest(b"configured runner"),
        )
        .unwrap(),
    ];
    let next = catalog
        .begin_isolated_scan(&coherent, now, now + WAIT)
        .unwrap();
    assert_eq!(next.len(), 2);
    assert!(
        next.iter()
            .all(|ticket| ticket.generation() == current.generation() + 1)
    );
    assert!(
        next.iter()
            .all(|ticket| catalog.status(ticket) == Some(&ScanStatus::Pending))
    );
    assert_eq!(catalog.status(&current), None);
}
