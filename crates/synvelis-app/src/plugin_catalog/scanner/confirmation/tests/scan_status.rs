use super::*;
use crate::plugin_catalog::ScanRejection;
use crate::plugin_catalog::scanner::ScanWorkError;
use ruviform_plugin_host::ArtifactScanError;

fn begin_isolated(f: &Fixtures, catalog: &mut PluginCatalog) -> Vec<ScanTicket> {
    let now = Instant::now();
    catalog
        .begin_isolated_scan(&[f.grant(0), f.grant(1)], now, now + WAIT)
        .unwrap()
}

fn worker(
    f: &Fixtures,
    catalog: &mut PluginCatalog,
    tickets: &[ScanTicket],
    index: usize,
    cancelled: bool,
) -> ScanCompletion {
    let plan = catalog
        .prepare_isolated_scan(&tickets[index], f.grant(index))
        .unwrap();
    thread::spawn(move || plan.run(&AtomicBool::new(cancelled)))
        .join()
        .unwrap()
}

#[test]
fn isolated_scan_terminals_replace_pending_before_confirmation() {
    for (failure, want_error, want_state) in [
        (
            "module-changed",
            ArtifactScanError::ArtifactMismatch,
            ScanStatus::Rejected(ScanRejection::ArtifactChanged),
        ),
        (
            "module-invalid",
            ArtifactScanError::InvalidArtifact,
            ScanStatus::Rejected(ScanRejection::UnreadableArtifact),
        ),
        (
            "runner-gone",
            ArtifactScanError::Unavailable,
            ScanStatus::Rejected(ScanRejection::AdapterUnavailable),
        ),
        (
            "runner-changed",
            ArtifactScanError::RunnerMismatch,
            ScanStatus::Rejected(ScanRejection::ProvenanceMismatch),
        ),
        (
            "cancelled",
            ArtifactScanError::Cancelled,
            ScanStatus::Cancelled,
        ),
    ] {
        let f = Fixtures::new();
        let mut catalog = PluginCatalog::default();
        f.seed_prior(&mut catalog);
        let prior = catalog.entries().to_vec();
        let generation = catalog.confirmed_generation();
        let tickets = begin_isolated(&f, &mut catalog);
        // Only the successful sibling's metadata is controlled. The failed
        // ticket runs the production non-UI RF worker, which refuses before
        // any fixture bytes can be executed.
        let sibling = f.completion(&mut catalog, &tickets[1], 1, "sibling");
        match failure {
            "module-changed" => std::fs::write(&f.modules[0], b"replacement").unwrap(),
            "module-invalid" => std::fs::remove_file(&f.modules[0]).unwrap(),
            "runner-gone" => std::fs::remove_file(&f.runner).unwrap(),
            "runner-changed" => std::fs::write(&f.runner, b"replacement").unwrap(),
            "cancelled" => (),
            _ => unreachable!(),
        }
        let packet = worker(&f, &mut catalog, &tickets, 0, failure == "cancelled");
        assert!(matches!(packet.outcome(), Err(ScanWorkError::Scanner(e)) if *e == want_error));
        assert!(matches!(
            catalog.capture_isolated_confirmation(vec![sibling, packet]),
            Err(ConfirmationError::NotVerified)
        ));
        assert_eq!(catalog.status(&tickets[0]), Some(&want_state), "{failure}");
        assert_eq!(
            catalog.status(&tickets[1]),
            Some(&ScanStatus::Verified(vec![row("sibling")]))
        );
        assert_eq!(
            catalog.confirm(tickets[0].generation()),
            Err(CatalogError::NotVerified)
        );
        catalog.expire(Instant::now() + WAIT * 2);
        assert_eq!(catalog.status(&tickets[0]), Some(&want_state));
        assert_eq!(catalog.entries(), prior.as_slice());
        assert_eq!(catalog.confirmed_generation(), generation);
        assert_eq!(catalog.projection()["scanner"], "unavailable");
    }
}

#[test]
fn failed_early_row_cannot_mutate_a_partial_foreign_stale_or_cancelled_batch() {
    for mode in [
        "partial",
        "foreign-sibling",
        "superseded",
        "cancelled",
        "expired",
    ] {
        let f = Fixtures::new();
        let mut catalog = PluginCatalog::default();
        let tickets = begin_isolated(&f, &mut catalog);
        let failed = worker(&f, &mut catalog, &tickets, 0, true);
        let mut packets = vec![failed];
        match mode {
            "partial" => (),
            "foreign-sibling" => {
                let mut foreign = PluginCatalog::default();
                let other = begin_isolated(&f, &mut foreign);
                assert_eq!(other, tickets);
                packets.push(f.completion(&mut foreign, &other[1], 1, "foreign"));
            }
            "superseded" | "cancelled" | "expired" => {
                packets.push(f.completion(&mut catalog, &tickets[1], 1, "own"));
                if mode == "superseded" {
                    begin_isolated(&f, &mut catalog);
                } else if mode == "expired" {
                    catalog.current.as_mut().unwrap().deadline = Instant::now();
                } else {
                    catalog.cancel(tickets[0].generation()).unwrap();
                }
            }
            _ => unreachable!(),
        }
        let before = catalog.projection();
        assert!(catalog.capture_isolated_confirmation(packets).is_err());
        assert_eq!(catalog.projection(), before, "{mode}");
    }
}

#[test]
fn a_complete_batch_records_each_typed_adapter_failure_without_a_preview() {
    let f = Fixtures::new();
    let mut catalog = PluginCatalog::default();
    let tickets = begin_isolated(&f, &mut catalog);
    let packets = [ArtifactScanError::TimedOut, ArtifactScanError::Unsupported]
        .into_iter()
        .enumerate()
        .map(|(index, response)| {
            let plan = catalog
                .prepare_isolated_scan(&tickets[index], f.grant(index))
                .unwrap();
            plan.run_using(&AtomicBool::new(false), |_, _, _, _, _| Err(response))
        })
        .collect();
    assert!(matches!(
        catalog.capture_isolated_confirmation(packets),
        Err(ConfirmationError::NotVerified)
    ));
    assert_eq!(catalog.status(&tickets[0]), Some(&ScanStatus::TimedOut));
    assert_eq!(
        catalog.status(&tickets[1]),
        Some(&ScanStatus::Rejected(ScanRejection::AdapterRejected))
    );
    assert!(catalog.entries().is_empty());
    assert_eq!(catalog.confirmed_generation(), None);
}
