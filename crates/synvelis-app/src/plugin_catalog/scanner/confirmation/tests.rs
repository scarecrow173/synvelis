mod receipt_status;
mod scan_status;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ruviform_plugin_core::{AdapterIdentity, ArtifactSha256, OwnedPluginDescriptor, sha256_hex};
use ruviform_plugin_host::ArtifactScanReport;

use super::ConfirmationError;
use crate::plugin_catalog::scanner::{ApprovedScanGrant, ScanCompletion};
use crate::plugin_catalog::{
    CatalogError, PluginCatalog, ScanAdapters, ScanObservation, ScanRejection, ScanStatus,
    ScanTicket,
};
use crate::plugin_registry::{ExplicitPluginArtifact, PluginArtifactFormat};

const OLD: &[u8] = b"previous approved selection";
const MODULES: [&[u8]; 4] = [
    b"owned module A bytes",
    b"owned module B bytes",
    b"owned module C bytes",
    b"owned module D bytes",
];
const RUNNER: &[u8] = b"owned runner bytes; never executed in confirmation tests";
const FORMAT: PluginArtifactFormat = PluginArtifactFormat::Vst3;
const WAIT: Duration = Duration::from_secs(20);
static SERIAL: AtomicU64 = AtomicU64::new(0);

struct Fixtures {
    root: PathBuf,
    modules: [PathBuf; MODULES.len()],
    runner: PathBuf,
}

impl Fixtures {
    fn new() -> Self {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = synvelis_test_support::test_tmp_dir()
            .canonicalize()
            .unwrap()
            .join(format!(
                "sv1047-confirm-{}-{now}-{serial}",
                std::process::id()
            ));
        std::fs::create_dir(&root).unwrap();
        let modules = std::array::from_fn(|index| root.join(format!("approved-{index}")));
        for (path, bytes) in modules.iter().zip(MODULES) {
            std::fs::write(path, bytes).unwrap();
        }
        let runner = root.join("approved-runner");
        std::fs::write(&runner, RUNNER).unwrap();
        Self {
            root,
            modules,
            runner,
        }
    }

    fn grant(&self, index: usize) -> ApprovedScanGrant {
        ApprovedScanGrant::new(
            FORMAT,
            self.modules[index].clone(),
            digest(MODULES[index]),
            self.runner.clone(),
            digest(RUNNER),
        )
        .unwrap()
    }

    fn begin(&self, catalog: &mut PluginCatalog, count: usize) -> Vec<ScanTicket> {
        let now = Instant::now();
        let selection = self
            .modules
            .iter()
            .take(count)
            .cloned()
            .map(choice)
            .collect();
        catalog
            .begin(
                selection,
                &ScanAdapters {
                    vst3: Some(self.grant(0).adapter_revision()),
                    clap: None,
                },
                now,
                now + WAIT,
            )
            .unwrap()
    }

    fn completion(
        &self,
        catalog: &mut PluginCatalog,
        ticket: &ScanTicket,
        index: usize,
        class: &str,
    ) -> ScanCompletion {
        let selected = catalog
            .prepare_isolated_scan(ticket, self.grant(index))
            .unwrap();
        // Only the scan observation is test-controlled. The revalidation
        // below reads actual pinned bytes. Nothing executes these files.
        selected.run_using(&AtomicBool::new(false), |_, _, _, _, _| {
            Ok(ArtifactScanReport {
                artifact_sha256: digest(MODULES[index]),
                adapter_identity: AdapterIdentity::new("vst3").unwrap(),
                runner_sha256: digest(RUNNER),
                descriptors: vec![row(class)],
            })
        })
    }

    fn seed_prior(&self, catalog: &mut PluginCatalog) {
        let path = self.root.join("last-good");
        std::fs::write(&path, OLD).unwrap();
        let now = Instant::now();
        let ticket = catalog
            .begin(
                vec![choice(path)],
                &ScanAdapters {
                    vst3: Some("last-good-legacy".to_owned()),
                    clap: None,
                },
                now,
                now + WAIT,
            )
            .unwrap()
            .remove(0);
        catalog
            .complete(
                &ticket,
                ScanObservation::Verified {
                    digest: digest(OLD),
                    adapter_rev: "last-good-legacy".to_owned(),
                    descriptors: vec![row("last-good")],
                },
                Instant::now(),
            )
            .unwrap();
        catalog.confirm(ticket.generation()).unwrap();
    }
}

impl Drop for Fixtures {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn digest(bytes: &[u8]) -> ArtifactSha256 {
    ArtifactSha256::new(sha256_hex(bytes)).unwrap()
}

fn choice(path: PathBuf) -> ExplicitPluginArtifact {
    ExplicitPluginArtifact {
        format: FORMAT,
        path,
    }
}

fn row(id: &str) -> OwnedPluginDescriptor {
    OwnedPluginDescriptor {
        id: id.to_owned(),
        name: id.to_owned(),
        ..OwnedPluginDescriptor::default()
    }
}

#[test]
fn preview_and_worker_result_only_publish_after_exact_owner_commit() {
    let f = Fixtures::new();
    let mut catalog = PluginCatalog::default();
    f.seed_prior(&mut catalog);
    let prior = catalog.entries().to_vec();
    let tickets = f.begin(&mut catalog, 2);
    let a = f.completion(&mut catalog, &tickets[0], 0, "verified-a");
    let b = f.completion(&mut catalog, &tickets[1], 1, "verified-b");
    let preview = catalog.capture_isolated_confirmation(vec![b, a]).unwrap();
    assert_eq!(preview.generation(), tickets[0].generation());
    assert_eq!(
        preview
            .rows()
            .map(|(_, row)| row.id.as_str())
            .collect::<Vec<_>>(),
        ["verified-a", "verified-b"]
    );
    assert!(matches!(
        catalog.status(&tickets[0]),
        Some(ScanStatus::Verified(_))
    ));
    assert_eq!(catalog.entries(), prior.as_slice());
    assert_eq!(
        catalog.confirm(preview.generation()),
        Err(CatalogError::NotVerified)
    );
    catalog.expire(Instant::now() + WAIT * 2);
    let plan = catalog
        .prepare_isolated_confirmation(preview, Instant::now() + WAIT)
        .unwrap();
    let late_cancel = plan.cancellation();
    let receipt = thread::spawn(move || plan.revalidate()).join().unwrap();
    assert_eq!(receipt.outcome(), Ok(()));
    assert_eq!(catalog.entries(), prior.as_slice());
    catalog.commit_isolated_confirmation(receipt).unwrap();
    assert!(
        !late_cancel.cancel(),
        "the exact commit already won the approval token"
    );
    assert_eq!(
        catalog.confirmed_generation(),
        Some(tickets[0].generation())
    );
    assert_eq!(
        catalog
            .entries()
            .iter()
            .map(|e| e.descriptor.id.as_str())
            .collect::<Vec<_>>(),
        ["verified-a", "verified-b"]
    );
    assert_eq!(catalog.entries()[1].ticket.digest(), &digest(MODULES[1]));
    assert_eq!(catalog.status(&tickets[0]), None);
}

#[test]
fn partial_class_sets_never_stage_one_row() {
    let f = Fixtures::new();
    let mut catalog = PluginCatalog::default();
    f.seed_prior(&mut catalog);
    let prior = catalog.entries().to_vec();
    let tickets = f.begin(&mut catalog, 2);
    let a = f.completion(&mut catalog, &tickets[0], 0, "only-one");
    assert!(matches!(
        catalog.capture_isolated_confirmation(vec![a]),
        Err(ConfirmationError::NotVerified)
    ));
    assert_eq!(catalog.status(&tickets[0]), Some(&ScanStatus::Pending));
    assert_eq!(catalog.status(&tickets[1]), Some(&ScanStatus::Pending));
    assert_eq!(catalog.entries(), prior.as_slice());
}

#[test]
fn authenticated_duplicate_marks_all_conflicts_without_hiding_other_terminals() {
    let f = Fixtures::new();
    let mut catalog = PluginCatalog::default();
    f.seed_prior(&mut catalog);
    let prior = catalog.entries().to_vec();
    let prior_generation = catalog.confirmed_generation();
    let now = Instant::now();
    let deadline = now + WAIT;
    let grants = (0..4).map(|index| f.grant(index)).collect::<Vec<_>>();
    let tickets = catalog.begin_isolated_scan(&grants, now, deadline).unwrap();
    let a = f.completion(&mut catalog, &tickets[0], 0, "same-id");
    let other = f.completion(&mut catalog, &tickets[1], 1, "other-id");
    let duplicate = f.completion(&mut catalog, &tickets[2], 2, "same-id");
    // The real worker observes cancellation before reading or executing any test file.
    let cancelled = catalog
        .prepare_isolated_scan(&tickets[3], f.grant(3))
        .unwrap()
        .run(&AtomicBool::new(true));
    assert!(matches!(
        catalog.capture_isolated_confirmation(vec![cancelled, duplicate, other, a]),
        Err(ConfirmationError::DuplicatePluginId)
    ));

    let rejected = ScanStatus::Rejected(ScanRejection::DuplicatePluginId);
    for at in [now, deadline] {
        catalog.expire(at);
        assert_eq!(catalog.status(&tickets[0]), Some(&rejected));
        assert_eq!(
            catalog.status(&tickets[1]),
            Some(&ScanStatus::Verified(vec![row("other-id")]))
        );
        assert_eq!(catalog.status(&tickets[2]), Some(&rejected));
        assert_eq!(catalog.status(&tickets[3]), Some(&ScanStatus::Cancelled));
        assert_eq!(catalog.entries(), prior.as_slice());
        assert_eq!(catalog.confirmed_generation(), prior_generation);
    }
    assert_eq!(
        catalog.confirm(tickets[0].generation()),
        Err(CatalogError::NotVerified)
    );
}

#[test]
fn duplicate_before_foreign_packet_does_not_expose_any_terminal_row() {
    let f = Fixtures::new();
    let mut owner = PluginCatalog::default();
    let mut foreign = PluginCatalog::default();
    let now = Instant::now();
    let grants = (0..3).map(|index| f.grant(index)).collect::<Vec<_>>();
    let own = owner.begin_isolated_scan(&grants, now, now + WAIT).unwrap();
    let other = foreign
        .begin_isolated_scan(&grants, now, now + WAIT)
        .unwrap();
    assert_eq!(own, other);
    let a = f.completion(&mut owner, &own[0], 0, "same-id");
    let b = f.completion(&mut owner, &own[1], 1, "same-id");
    let wrong = f.completion(&mut foreign, &other[2], 2, "foreign");
    let before = owner.projection();
    assert!(matches!(
        owner.capture_isolated_confirmation(vec![a, b, wrong]),
        Err(ConfirmationError::Stale)
    ));
    assert_eq!(owner.projection(), before);
}

#[test]
fn identical_shaped_foreign_catalog_cannot_replay_packet_or_preview() {
    let f = Fixtures::new();
    let mut first = PluginCatalog::default();
    let mut second = PluginCatalog::default();
    let a = f.begin(&mut first, 1).remove(0);
    let b = f.begin(&mut second, 1).remove(0);
    assert_eq!(a, b, "numeric generation and pins alone are not an issuer");
    let original = f.completion(&mut first, &a, 0, "verified");
    let foreign = f.completion(&mut second, &b, 0, "verified");
    assert!(matches!(
        first.capture_isolated_confirmation(vec![foreign]),
        Err(ConfirmationError::Stale)
    ));
    // Start a new, identically shaped pair and stage both exact previews.
    // Distinct live authority tokens must still make cross-catalog use fail.
    assert!(matches!(
        original.outcome(),
        Ok(ScanObservation::Verified { .. })
    ));
    let a = f.begin(&mut first, 1).remove(0);
    let b = f.begin(&mut second, 1).remove(0);
    assert_eq!(a, b);
    let pa = f.completion(&mut first, &a, 0, "verified");
    let pb = f.completion(&mut second, &b, 0, "verified");
    let preview = first.capture_isolated_confirmation(vec![pa]).unwrap();
    let own_second = second.capture_isolated_confirmation(vec![pb]).unwrap();
    assert!(matches!(
        second.prepare_isolated_confirmation(preview, Instant::now() + WAIT),
        Err(ConfirmationError::Stale)
    ));
    assert!(
        second
            .prepare_isolated_confirmation(own_second, Instant::now() + WAIT)
            .is_ok()
    );
    assert_eq!(first.entries(), []);
    assert_eq!(second.entries(), []);
}

#[test]
fn module_or_runner_replacement_and_disappearance_refuse_atomic_commit() {
    for which in [
        "module-changed",
        "module-missing",
        "runner-changed",
        "runner-missing",
    ] {
        let f = Fixtures::new();
        let mut catalog = PluginCatalog::default();
        f.seed_prior(&mut catalog);
        let prior = catalog.entries().to_vec();
        let ticket = f.begin(&mut catalog, 1).remove(0);
        let actual = f.completion(&mut catalog, &ticket, 0, "verified");
        let preview = catalog.capture_isolated_confirmation(vec![actual]).unwrap();
        let err = match which {
            "module-changed" => {
                std::fs::write(&f.modules[0], b"changed module").unwrap();
                ConfirmationError::ArtifactChanged
            }
            "module-missing" => {
                std::fs::remove_file(&f.modules[0]).unwrap();
                ConfirmationError::ArtifactRead(std::io::ErrorKind::NotFound)
            }
            "runner-changed" => {
                std::fs::write(&f.runner, b"changed runner").unwrap();
                ConfirmationError::RunnerChanged
            }
            "runner-missing" => {
                std::fs::remove_file(&f.runner).unwrap();
                ConfirmationError::RunnerRead(std::io::ErrorKind::NotFound)
            }
            _ => unreachable!(),
        };
        // Preparation is pure even when a selected file is already gone.
        let plan = catalog
            .prepare_isolated_confirmation(preview, Instant::now() + WAIT)
            .unwrap();
        let receipt = plan.revalidate();
        assert_eq!(receipt.outcome(), Err(err), "{which}");
        assert_eq!(
            catalog.commit_isolated_confirmation(receipt),
            Err(err),
            "{which}"
        );
        assert_eq!(catalog.entries(), prior.as_slice());
    }
}

#[test]
fn replaced_generation_or_owner_cancel_refuses_good_queued_receipt() {
    let f = Fixtures::new();
    for supersede in [false, true] {
        let mut catalog = PluginCatalog::default();
        f.seed_prior(&mut catalog);
        let prior = catalog.entries().to_vec();
        let ticket = f.begin(&mut catalog, 1).remove(0);
        let packet = f.completion(&mut catalog, &ticket, 0, "verified");
        let preview = catalog.capture_isolated_confirmation(vec![packet]).unwrap();
        let plan = catalog
            .prepare_isolated_confirmation(preview, Instant::now() + WAIT)
            .unwrap();
        let receipt = plan.revalidate();
        assert_eq!(receipt.outcome(), Ok(()));
        let expected = if supersede {
            let newer = f.begin(&mut catalog, 1).remove(0);
            assert_ne!(newer.generation(), ticket.generation());
            ConfirmationError::Stale
        } else {
            catalog.cancel(ticket.generation()).unwrap();
            ConfirmationError::Cancelled
        };
        assert_eq!(catalog.commit_isolated_confirmation(receipt), Err(expected));
        assert_eq!(catalog.entries(), prior.as_slice());
    }
}

#[test]
fn cancelled_or_expired_worker_refuses_before_reading_file() {
    let f = Fixtures::new();
    for cancel in [true, false] {
        std::fs::write(&f.modules[0], MODULES[0]).unwrap();
        let mut catalog = PluginCatalog::default();
        let ticket = f.begin(&mut catalog, 1).remove(0);
        let packet = f.completion(&mut catalog, &ticket, 0, "verified");
        let preview = catalog.capture_isolated_confirmation(vec![packet]).unwrap();
        let mut plan = catalog
            .prepare_isolated_confirmation(preview, Instant::now() + WAIT)
            .unwrap();
        std::fs::remove_file(&f.modules[0]).unwrap();
        let expected = if cancel {
            assert!(plan.cancellation().cancel());
            ConfirmationError::Cancelled
        } else {
            plan.deadline = Instant::now();
            ConfirmationError::TimedOut
        };
        let receipt = plan.revalidate();
        assert_eq!(receipt.outcome(), Err(expected));
        assert_eq!(catalog.commit_isolated_confirmation(receipt), Err(expected));
        assert_eq!(catalog.entries(), []);
    }
}

#[test]
fn elapsed_confirmation_deadline_discards_even_a_positive_worker_receipt() {
    let f = Fixtures::new();
    let mut catalog = PluginCatalog::default();
    f.seed_prior(&mut catalog);
    let prior = catalog.entries().to_vec();
    let ticket = f.begin(&mut catalog, 1).remove(0);
    let packet = f.completion(&mut catalog, &ticket, 0, "verified");
    let preview = catalog.capture_isolated_confirmation(vec![packet]).unwrap();
    let plan = catalog
        .prepare_isolated_confirmation(preview, Instant::now() + WAIT)
        .unwrap();
    let mut receipt = plan.revalidate();
    assert_eq!(receipt.outcome(), Ok(()));
    receipt.deadline = Instant::now();
    assert_eq!(
        catalog.commit_isolated_confirmation(receipt),
        Err(ConfirmationError::TimedOut)
    );
    assert_eq!(catalog.entries(), prior.as_slice());
}

#[test]
fn cancellation_of_positive_receipt_claim_is_one_shot_and_keeps_last_good() {
    let f = Fixtures::new();
    let mut catalog = PluginCatalog::default();
    f.seed_prior(&mut catalog);
    let prior = catalog.entries().to_vec();
    let ticket = f.begin(&mut catalog, 1).remove(0);
    let packet = f.completion(&mut catalog, &ticket, 0, "verified");
    let preview = catalog.capture_isolated_confirmation(vec![packet]).unwrap();
    let plan = catalog
        .prepare_isolated_confirmation(preview, Instant::now() + WAIT)
        .unwrap();
    let cancel = plan.cancellation();
    let receipt = plan.revalidate();
    assert_eq!(receipt.outcome(), Ok(()));
    assert!(cancel.cancel());
    assert!(
        !cancel.cancel(),
        "the terminal claim cannot be won a second time"
    );
    assert_eq!(
        catalog.commit_isolated_confirmation(receipt),
        Err(ConfirmationError::Cancelled)
    );
    assert_eq!(catalog.entries(), prior.as_slice());
}
