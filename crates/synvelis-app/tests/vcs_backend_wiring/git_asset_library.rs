//! Product Library operations over a real, explicitly bound Git source.
//! Not a claim about native configuration, pointer input or hosted Git.
//! Reuses the VCS test's isolated real repository, not its VCS provider.

use super::{Repo, TempTree, bundle_str, library_support as ui};
use ruviform_ui::BackendReport;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use std::sync::Arc;
use synvelis_app::SynvelisApp;
use synvelis_library::{
    GitRemoteConfig, GitRemoteProvider, GitRemoteUrl, PrincipalId, ProviderDescriptor, ProviderId,
    ProviderKind, ProviderRegistry,
};
use synvelis_workspace::LibraryBackend;

fn product() -> SynvelisApp {
    SynvelisApp::new_with_local_bundle_imports(BackendReport::available("gpui", "test".to_owned()))
}

fn remote_with_two_revisions(bytes_a: &[u8], bytes_b: &[u8]) -> (Repo, String) {
    let repo = Repo::new("asset-remote").expect("the real Git Asset Library test requires git");
    repo.git(&["config", "uploadpack.allowFilter", "true"]);
    repo.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
    let asset = repo.root.join("take.wav");
    fs::write(&asset, bytes_a).unwrap();
    let fixed = repo.commit_all("pinned take");
    fs::write(&asset, bytes_b).unwrap();
    let new_head = repo.commit_all("new take at the same path");
    assert_ne!(fixed, new_head);

    (repo, fixed)
}

fn bound_product(repo: &Repo, fixed: &str, files: &TempTree) -> (SynvelisApp, ProviderId) {
    let provider_id = ProviderId::new(0x89);
    let mut config = GitRemoteConfig::new(
        GitRemoteUrl::parse(&bundle_str(&repo.root)).unwrap(),
        files.join("mirror"),
    );
    fixed.clone_into(&mut config.reference);
    let provider = GitRemoteProvider::new(provider_id, config);
    let mut registry = ProviderRegistry::new();
    registry
        .register(
            ProviderDescriptor {
                id: provider_id,
                kind: ProviderKind::GitRemote,
                display_name: "Pinned samples".into(),
            },
            Arc::new(provider),
        )
        .unwrap();
    let mut app = product();
    app.set_library_backend(LibraryBackend {
        registry: Arc::new(registry),
        principal: PrincipalId::new("test").unwrap(),
        cache: None,
    });
    (app, provider_id)
}

#[test]
fn displayed_git_commit_imports_its_blob_with_branch_at_a_different_revision() {
    const A: &[u8] = b"one original sample";
    const B: &[u8] = b"two replaced sample";
    let (repo, fixed) = remote_with_two_revisions(A, B);
    let files = TempTree::new("git-library-product");
    let bundle = files.join("bundle");
    let (mut app, provider_id) = bound_product(&repo, &fixed, &files);
    let bundle_name = bundle_str(&bundle);
    app.project_new(&bundle_name, Some("git-import")).unwrap();
    let view = ui::open_view(&mut app);
    let rev = app.workspace().session().revision().0;
    ui::action(
        &mut app,
        &view,
        json!({"action":"provider.select","provider":provider_id.to_tagged()}),
    );
    ui::action(&mut app, &view, json!({"action":"browse.refresh"}));
    let state = ui::proj(&mut app, &view);
    let rows = state["state"]["entries"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["display_name"], "take.wav");
    let locator = rows[0]["locator"].as_str().unwrap();
    ui::action(
        &mut app,
        &view,
        json!({"action":"entry.select","locator":locator}),
    );
    ui::action(
        &mut app,
        &view,
        json!({"action":"entry.pin","locator":locator}),
    );
    let pinned = ui::proj(&mut app, &view);
    assert_eq!(
        pinned["state"]["pin"]["proof_revision"],
        format!("commit:{fixed}")
    );
    assert_eq!(app.workspace().session().revision().0, rev);
    ui::action(
        &mut app,
        &view,
        json!({"action":"import.submit","locator":locator,"import_id":89}),
    );
    let job = ui::wait_job(&mut app, &ui::import_key(89));
    assert_eq!(job["terminal"]["kind"], "committed-live", "{job}");
    assert_eq!(app.workspace().session().revision().0, rev + 1);
    let digest_a = format!("{:x}", Sha256::digest(A));
    let digest_b = format!("{:x}", Sha256::digest(B));
    assert_eq!(
        ui::proj(&mut app, &view)["state"]["import"]["content_digest"],
        digest_a
    );
    let blobs = bundle.join("media/blobs/sha256");
    assert_eq!(fs::read(blobs.join(&digest_a)).unwrap(), A);
    assert!(!blobs.join(digest_b).exists());
    let expected_assets = app.workspace().session().project().assets.clone();
    assert_eq!(expected_assets.len(), 1);
    app.project_save().unwrap();
    drop(app);
    drop(repo);
    let mut reopened = product();
    reopened.project_open(&bundle_name).unwrap();
    assert_eq!(
        reopened.workspace().session().project().assets,
        expected_assets
    );
    assert_eq!(fs::read(blobs.join(digest_a)).unwrap(), A);
}
