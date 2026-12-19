//! Controlled real-ABI workflow for tracked RF fixtures only. The Rust test is
//! the trusted owner; the runtime's test service receives no inputs and
//! cannot create a grant. This is not a product UI or plugin-load test.
//!
//! The duplicate test needs two unmodified CLAP fixture builds from the exact
//! RF lock revision. Keep the ordinary cdylib, then produce a second with
//! `cargo rustc --locked -p ruviform-plugin-test-clap --lib -- -C debuginfo=1 -C strip=none`
//! (ordinary build uses debuginfo=0 and strips debug information).
//! Keep the outputs in separate directories
//! with the original filename. Supply the second path and independent
//! SHA-256 as `SV1047_RF_CLAP_DUPLICATE_MODULE` and its `_SHA256` receipt;
//! both use the same already pinned CLAP runner.

use std::fs;
use std::time::{Duration, Instant};

use ruviform_ui::ipc::JobState;

use super::{Fixture, await_terminal_by, runtime, start};
use crate::plugin_catalog::scanner::confirmation::{
    CatalogConfirmationPreview, CatalogConfirmationReceipt, ConfirmationError,
};
use crate::plugin_catalog::scanner::controlled_fixture::ControlledFixture;
use crate::plugin_catalog::scanner::jobs::{ScanJobPoll, ScanJobs};
use crate::plugin_catalog::scanner::{ApprovedScanGrant, ScanCompletion};
use crate::plugin_catalog::{
    CatalogEntry, PluginCatalog, ScanObservation, ScanRejection, ScanStatus, ScanTicket,
};
use crate::plugin_registry::PluginArtifactFormat;

const DEADLINE: Duration = Duration::from_secs(30);
// `vst3::uid` byte order is platform-dependent. This is the same raw-TUID
// regression pin used by the upstream fixture's own real-ABI tests.
#[cfg(target_os = "windows")]
const VST3_GAIN_ID: &str = "218a4f6d7c3b059ef1a24c68b9d37e51";
#[cfg(not(target_os = "windows"))]
const VST3_GAIN_ID: &str = "6d4f8a213b7c9e05f1a24c68b9d37e51";
const CLAP_GAIN_ID: &str = "org.ruviform-test.clap-test-gain";

fn scan_completions(
    catalog: &mut PluginCatalog,
    grants: Vec<ApprovedScanGrant>,
) -> (Vec<ScanTicket>, Vec<ScanCompletion>) {
    let prior = catalog.entries().to_vec();
    let prior_generation = catalog.confirmed_generation();
    let now = Instant::now();
    let deadline = now + DEADLINE;
    let tickets = catalog.begin_isolated_scan(&grants, now, deadline).unwrap();
    let mut jobs = ScanJobs::default();
    let mut completions = Vec::new();
    for (ticket, grant) in tickets.iter().zip(grants) {
        let spec = jobs.prepare(catalog, ticket, grant).unwrap();
        let mut rt = runtime(spec);
        let id = start(&mut rt);
        assert!(await_terminal_by(&mut rt, id, JobState::Finished, deadline).is_some());
        let ScanJobPoll::Terminal(Ok(pending)) = jobs.poll(catalog) else {
            panic!("expected the real scan's private terminal packet for {ticket:?}");
        };
        assert_eq!(pending.ticket(), ticket);
        assert_eq!(catalog.status(ticket), Some(&ScanStatus::Pending));
        assert_eq!(catalog.entries(), prior.as_slice());
        assert_eq!(catalog.confirmed_generation(), prior_generation);
        completions.push(pending);
    }
    // Exercise correlation by exact ticket rather than arrival order.
    completions.reverse();
    (tickets, completions)
}

fn scan(
    catalog: &mut PluginCatalog,
    grants: Vec<ApprovedScanGrant>,
) -> (Vec<ScanTicket>, CatalogConfirmationPreview) {
    let prior = catalog.entries().to_vec();
    let prior_generation = catalog.confirmed_generation();
    let (tickets, completions) = scan_completions(catalog, grants);
    let preview = catalog.capture_isolated_confirmation(completions).unwrap();
    assert_eq!(catalog.entries(), prior.as_slice());
    assert_eq!(catalog.confirmed_generation(), prior_generation);
    (tickets, preview)
}

fn rows(preview: &CatalogConfirmationPreview) -> Vec<CatalogEntry> {
    preview
        .rows()
        .map(|(ticket, descriptor)| CatalogEntry {
            ticket: ticket.clone(),
            descriptor: descriptor.clone(),
        })
        .collect()
}

fn assert_fixture_rows(rows: &[CatalogEntry], ticket: &ScanTicket) {
    // Pinned RF fixture factory tables, independent of the scan report.
    let (gain_id, class_count) = match ticket.format() {
        PluginArtifactFormat::Vst3 => (VST3_GAIN_ID, 8), // 13 rows minus 5 controllers
        PluginArtifactFormat::Clap => (CLAP_GAIN_ID, 7),
    };
    let classes: Vec<_> = rows.iter().filter(|row| &row.ticket == ticket).collect();
    assert_eq!(classes.len(), class_count);
    assert!(
        classes
            .iter()
            .any(|row| row.descriptor.id == gain_id && row.descriptor.name == "test_gain")
    );
    assert!(
        classes
            .iter()
            .any(|row| row.descriptor.name == "test_editor")
    );
}

fn confirm_off_ui(
    catalog: &mut PluginCatalog,
    preview: CatalogConfirmationPreview,
    before_revalidation: impl FnOnce(),
) -> CatalogConfirmationReceipt {
    let prepared = catalog
        .prepare_isolated_confirmation(preview, Instant::now() + DEADLINE)
        .unwrap();
    before_revalidation();
    std::thread::spawn(move || prepared.revalidate())
        .join()
        .unwrap()
}

#[test]
#[ignore = "requires exact pinned Ruviform VST3/CLAP runner and fixture receipts"]
fn real_isolated_batch_rejects_changed_module_then_commits_explicit_retry() {
    let vst3 = ControlledFixture::from_build_receipt(PluginArtifactFormat::Vst3);
    let clap = ControlledFixture::from_build_receipt(PluginArtifactFormat::Clap);
    let mut catalog = PluginCatalog::default();
    let (seed, preview) = scan(&mut catalog, vec![vst3.grant(vst3.module())]);
    let prior = rows(&preview);
    assert_fixture_rows(&prior, &seed[0]);
    let receipt = confirm_off_ui(&mut catalog, preview, || {});
    assert_eq!(receipt.outcome(), Ok(()));
    assert_eq!(catalog.entries(), []);
    catalog.commit_isolated_confirmation(receipt).unwrap();
    let prior_generation = Some(seed[0].generation());
    assert_eq!(catalog.entries(), prior.as_slice());
    assert_eq!(catalog.confirmed_generation(), prior_generation);

    let workspace = Fixture::new();
    let copied = workspace.root.join(clap.module().file_name().unwrap());
    fs::copy(clap.module(), &copied).unwrap();
    let pair = || vec![vst3.grant(vst3.module()), clap.grant(&copied)];
    let (failed, preview) = scan(&mut catalog, pair());
    let candidate_rows = rows(&preview);
    assert_fixture_rows(&candidate_rows, &failed[0]);
    assert_fixture_rows(&candidate_rows, &failed[1]);
    let receipt = confirm_off_ui(&mut catalog, preview, || {
        // After the scan and approval, replace only the disposable copy.
        // Revalidation reads it; nothing loads it. Restore before retrying.
        let changed = workspace.root.join("changed.test-data");
        fs::write(&changed, b"changed after the controlled scan").unwrap();
        fs::rename(&changed, &copied).unwrap();
    });
    assert_eq!(receipt.outcome(), Err(ConfirmationError::ArtifactChanged));
    assert_eq!(catalog.entries(), prior.as_slice());
    assert_eq!(
        catalog.commit_isolated_confirmation(receipt),
        Err(ConfirmationError::ArtifactChanged),
    );
    assert!(matches!(
        catalog.status(&failed[0]),
        Some(ScanStatus::Verified(_))
    ));
    assert_eq!(
        catalog.status(&failed[1]),
        Some(&ScanStatus::Rejected(ScanRejection::ArtifactChanged)),
    );
    assert_eq!(catalog.entries(), prior.as_slice());
    assert_eq!(catalog.confirmed_generation(), prior_generation);

    fs::copy(clap.module(), &copied).unwrap();
    let (retry, preview) = scan(&mut catalog, pair());
    assert!(retry[0].generation() > failed[0].generation());
    let expected = rows(&preview);
    assert_fixture_rows(&expected, &retry[0]);
    assert_fixture_rows(&expected, &retry[1]);
    assert_eq!(expected.len(), 15);
    assert!(expected[..8].iter().all(|row| row.ticket == retry[0]));
    assert!(expected[8..].iter().all(|row| row.ticket == retry[1]));
    let receipt = confirm_off_ui(&mut catalog, preview, || {});
    assert_eq!(receipt.outcome(), Ok(()));
    assert_eq!(catalog.entries(), prior.as_slice());
    assert_eq!(catalog.confirmed_generation(), prior_generation);
    catalog.commit_isolated_confirmation(receipt).unwrap();
    assert_eq!(catalog.entries(), expected.as_slice());
    assert_eq!(catalog.confirmed_generation(), Some(retry[0].generation()));
    assert_eq!(catalog.status(&retry[0]), None);
    assert_eq!(catalog.status(&retry[1]), None);
}

#[test]
#[ignore = "requires exact pinned RF fixture receipts including the independently built second CLAP"]
fn real_isolated_duplicate_class_rejects_both_artifacts_and_allows_fresh_retry() {
    let vst3 = ControlledFixture::from_build_receipt(PluginArtifactFormat::Vst3);
    let clap = ControlledFixture::from_build_receipt(PluginArtifactFormat::Clap);
    let alternate = clap.duplicate_clap_from_build_receipt();
    let mut catalog = PluginCatalog::default();
    let (seed, preview) = scan(&mut catalog, vec![vst3.grant(vst3.module())]);
    let prior = rows(&preview);
    assert_fixture_rows(&prior, &seed[0]);
    let receipt = confirm_off_ui(&mut catalog, preview, || {});
    catalog.commit_isolated_confirmation(receipt).unwrap();
    let prior_generation = catalog.confirmed_generation();

    let (tickets, completions) = scan_completions(
        &mut catalog,
        vec![
            clap.grant(clap.module()),
            vst3.grant(vst3.module()),
            alternate.grant(alternate.module()),
        ],
    );
    assert_ne!(tickets[0].digest(), tickets[2].digest());
    assert_eq!(tickets[0].adapter_revision(), tickets[2].adapter_revision());
    let expected_clap_rows = completions
        .iter()
        .filter(|packet| packet.ticket().format() == PluginArtifactFormat::Clap)
        .map(|packet| {
            let Ok(ScanObservation::Verified {
                digest,
                descriptors,
                ..
            }) = packet.outcome()
            else {
                panic!("each duplicate candidate must first pass the real RF scan");
            };
            assert_eq!(digest, packet.ticket().digest());
            assert_eq!(descriptors.len(), 7);
            assert!(descriptors.iter().any(|row| row.id == CLAP_GAIN_ID));
            descriptors
        })
        .collect::<Vec<_>>();
    assert_eq!(expected_clap_rows.len(), 2);
    assert_eq!(expected_clap_rows[0], expected_clap_rows[1]);

    assert!(matches!(
        catalog.capture_isolated_confirmation(completions),
        Err(ConfirmationError::DuplicatePluginId)
    ));
    catalog.expire(Instant::now() + DEADLINE);
    for ticket in [&tickets[0], &tickets[2]] {
        assert_eq!(
            catalog.status(ticket),
            Some(&ScanStatus::Rejected(ScanRejection::DuplicatePluginId))
        );
    }
    assert!(matches!(
        catalog.status(&tickets[1]),
        Some(ScanStatus::Verified(descriptors)) if descriptors.len() == 8
    ));
    assert_eq!(catalog.confirmed_generation(), prior_generation);
    assert_eq!(catalog.entries(), prior.as_slice());

    let (retry, preview) = scan(
        &mut catalog,
        vec![vst3.grant(vst3.module()), clap.grant(clap.module())],
    );
    assert!(retry[0].generation() > tickets[0].generation());
    let expected = rows(&preview);
    assert_fixture_rows(&expected, &retry[0]);
    assert_fixture_rows(&expected, &retry[1]);
    let receipt = confirm_off_ui(&mut catalog, preview, || {});
    assert_eq!(catalog.entries(), prior.as_slice());
    catalog.commit_isolated_confirmation(receipt).unwrap();
    assert_eq!(catalog.entries(), expected.as_slice());
    assert_eq!(catalog.confirmed_generation(), Some(retry[0].generation()));
}
