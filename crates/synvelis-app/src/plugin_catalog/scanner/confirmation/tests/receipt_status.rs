use super::{ConfirmationError, Fixtures, Instant, PluginCatalog, WAIT};

// A private file check must become an observable candidate outcome, not
// leave the failed selection "verified" after its one-shot approval is spent.
#[test]
fn isolated_revalidation_projects_only_the_affected_files_and_keeps_last_good() {
    for (case, expected) in [
        ("missing", ["verified", "missing-artifact"]),
        ("changed", ["verified", "artifact-changed"]),
        ("unreadable", ["verified", "unreadable-artifact"]),
        ("runner-missing", ["adapter-unavailable"; 2]),
        ("runner-changed", ["provenance-mismatch"; 2]),
        ("distinct-runner", ["verified", "adapter-unavailable"]),
    ] {
        let f = Fixtures::new();
        let separate = Fixtures::new();
        let second = if case == "distinct-runner" {
            &separate
        } else {
            &f
        };
        let mut catalog = PluginCatalog::default();
        f.seed_prior(&mut catalog);
        let old = catalog.entries().to_vec();
        let now = Instant::now();
        let tickets = catalog
            .begin_isolated_scan(&[f.grant(0), second.grant(1)], now, now + WAIT)
            .unwrap();
        let a = f.completion(&mut catalog, &tickets[0], 0, "a");
        let b = second.completion(&mut catalog, &tickets[1], 1, "b");
        let shown = catalog.capture_isolated_confirmation(vec![b, a]).unwrap();
        let plan = catalog
            .prepare_isolated_confirmation(shown, Instant::now() + WAIT)
            .unwrap();
        match case {
            "missing" => std::fs::remove_file(&f.modules[1]).unwrap(),
            "changed" => std::fs::write(&f.modules[1], b"replacement").unwrap(),
            "unreadable" => {
                std::fs::remove_file(&f.modules[1]).unwrap();
                std::fs::create_dir(&f.modules[1]).unwrap();
            }
            "runner-missing" | "distinct-runner" => std::fs::remove_file(&second.runner).unwrap(),
            "runner-changed" => std::fs::write(&f.runner, b"replacement").unwrap(),
            _ => unreachable!(),
        }
        let receipt = plan.revalidate();
        let failure = receipt.outcome().unwrap_err();
        assert_eq!(catalog.commit_isolated_confirmation(receipt), Err(failure));
        let state = catalog.projection();
        let rows = state["candidate"]["results"].as_array().unwrap();
        assert_eq!(rows.len(), expected.len());
        for (row, expected) in rows.iter().zip(expected) {
            let result = &row["result"];
            if expected == "verified" {
                assert_eq!(result["state"], "verified", "{case}");
            } else {
                assert_eq!(result["state"], "rejected", "{case}");
                assert_eq!(result["reason"], expected, "{case}");
            }
        }
        assert_eq!(catalog.entries(), old.as_slice());
        assert_eq!(
            catalog.confirmed_generation(),
            Some(old[0].ticket.generation())
        );
    }
}

#[test]
fn cancelled_or_superseded_negative_receipts_cannot_reject_current_rows() {
    for cancel in [false, true] {
        let f = Fixtures::new();
        let mut catalog = PluginCatalog::default();
        f.seed_prior(&mut catalog);
        let old = catalog.entries().to_vec();
        let now = Instant::now();
        let ticket = catalog
            .begin_isolated_scan(&[f.grant(0)], now, now + WAIT)
            .unwrap()
            .remove(0);
        let completion = f.completion(&mut catalog, &ticket, 0, "a");
        let shown = catalog
            .capture_isolated_confirmation(vec![completion])
            .unwrap();
        let plan = catalog
            .prepare_isolated_confirmation(shown, Instant::now() + WAIT)
            .unwrap();
        let stop = plan.cancellation();
        std::fs::remove_file(&f.modules[0]).unwrap();
        let receipt = plan.revalidate();
        assert_eq!(
            receipt.outcome(),
            Err(ConfirmationError::ArtifactRead(
                std::io::ErrorKind::NotFound
            ))
        );
        let expected = if cancel {
            assert!(stop.cancel());
            ConfirmationError::Cancelled
        } else {
            catalog
                .begin_isolated_scan(&[f.grant(0)], now, now + WAIT)
                .unwrap();
            ConfirmationError::Stale
        };
        let before = catalog.projection();
        assert_eq!(catalog.commit_isolated_confirmation(receipt), Err(expected));
        assert_eq!(catalog.projection(), before);
        assert_eq!(catalog.entries(), old.as_slice());
    }
}

#[test]
fn timed_out_confirmation_reissues_without_publishing_and_rechecks_approved_bytes() {
    for artifact_changed in [false, true] {
        let f = Fixtures::new();
        let mut catalog = PluginCatalog::default();
        f.seed_prior(&mut catalog);
        let old = catalog.entries().to_vec();
        let now = Instant::now();
        let ticket = catalog
            .begin_isolated_scan(&[f.grant(0)], now, now + WAIT)
            .unwrap()
            .remove(0);
        let generation = ticket.generation();
        let completion = f.completion(&mut catalog, &ticket, 0, "retry");
        let shown = catalog
            .capture_isolated_confirmation(vec![completion])
            .unwrap();
        let plan = catalog
            .prepare_isolated_confirmation(shown, Instant::now() + WAIT)
            .unwrap();
        let old_cancellation = plan.cancellation();
        let mut receipt = plan.revalidate();
        assert_eq!(receipt.outcome(), Ok(()));
        receipt.deadline = Instant::now();
        let (result, retry) = catalog.commit_confirmation_for_owner(receipt);
        assert_eq!(result, Err(ConfirmationError::TimedOut));
        let retry = retry.expect("current verified candidate can be approved again");
        assert_eq!(retry.generation(), generation);
        assert_eq!(catalog.entries(), old.as_slice());
        assert!(!old_cancellation.cancel(), "the old approval is retired");

        if artifact_changed {
            std::fs::write(&f.modules[0], b"replacement").unwrap();
        }
        let receipt = catalog
            .prepare_isolated_confirmation(retry, Instant::now() + WAIT)
            .unwrap()
            .revalidate();
        let (result, retry) = catalog.commit_confirmation_for_owner(receipt);
        assert!(retry.is_none());
        if artifact_changed {
            assert_eq!(result, Err(ConfirmationError::ArtifactChanged));
            assert_eq!(catalog.entries(), old.as_slice());
        } else {
            assert_eq!(result, Ok(()));
            assert_eq!(catalog.confirmed_generation(), Some(generation));
            assert_ne!(catalog.entries(), old.as_slice());
        }
    }
}

#[test]
fn cancelled_or_superseded_expired_receipt_never_reissues() {
    for cancel in [false, true] {
        let f = Fixtures::new();
        let mut catalog = PluginCatalog::default();
        f.seed_prior(&mut catalog);
        let old = catalog.entries().to_vec();
        let now = Instant::now();
        let ticket = catalog
            .begin_isolated_scan(&[f.grant(0)], now, now + WAIT)
            .unwrap()
            .remove(0);
        let completion = f.completion(&mut catalog, &ticket, 0, "stale");
        let shown = catalog
            .capture_isolated_confirmation(vec![completion])
            .unwrap();
        let plan = catalog
            .prepare_isolated_confirmation(shown, Instant::now() + WAIT)
            .unwrap();
        let cancellation = plan.cancellation();
        let mut receipt = plan.revalidate();
        receipt.deadline = Instant::now();
        let expected = if cancel {
            assert!(cancellation.cancel());
            ConfirmationError::Cancelled
        } else {
            catalog
                .begin_isolated_scan(&[f.grant(0)], now, now + WAIT)
                .unwrap();
            ConfirmationError::Stale
        };
        let before = catalog.projection();
        let (result, retry) = catalog.commit_confirmation_for_owner(receipt);
        assert_eq!(result, Err(expected));
        assert!(retry.is_none());
        assert_eq!(catalog.projection(), before);
        assert_eq!(catalog.entries(), old.as_slice());
    }
}

#[test]
fn product_owner_accepts_fresh_confirm_after_a_timed_out_receipt_only() {
    use crate::app::SynvelisApp;
    use ruviform_ui::{BackendReport, CallOutcome};
    use serde_json::json;

    let f = Fixtures::new();
    let mut app = SynvelisApp::new(BackendReport::available("test", "0".to_owned()));
    let catalog = app.plugin_catalog_mut();
    f.seed_prior(catalog);
    let old = catalog.entries().to_vec();
    let now = Instant::now();
    let ticket = catalog
        .begin_isolated_scan(&[f.grant(0)], now, now + WAIT)
        .unwrap()
        .remove(0);
    let generation = ticket.generation();
    let completion = f.completion(catalog, &ticket, 0, "retry-through-owner");
    let shown = catalog
        .capture_isolated_confirmation(vec![completion])
        .unwrap();
    let plan = catalog
        .prepare_isolated_confirmation(shown, Instant::now() + WAIT)
        .unwrap();
    let old_cancellation = plan.cancellation();
    let mut receipt = plan.revalidate();
    receipt.deadline = Instant::now();

    assert_eq!(
        app.commit_plugin_catalog_receipt(receipt),
        Err(ConfirmationError::TimedOut)
    );
    assert_eq!(app.plugin_catalog().entries(), old.as_slice());
    assert!(!old_cancellation.cancel());
    assert!(
        app.plugin_catalog_confirm_call(&json!({"generation": generation - 1}))
            .is_err()
    );
    assert!(matches!(
        app.plugin_catalog_confirm_call(&json!({"generation": generation})),
        Ok(CallOutcome::Job(_))
    ));
    assert!(
        app.plugin_catalog_confirm_call(&json!({"generation": generation}))
            .is_err()
    );
    assert_eq!(app.plugin_catalog().entries(), old.as_slice());
}
