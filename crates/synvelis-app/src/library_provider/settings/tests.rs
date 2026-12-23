use super::*;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = synvelis_test_support::test_tmp_dir().join(format!(
            "syn1417-settings-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn rows(&self) -> LibraryConnections {
        let git = |n, name: &str| LibraryConnection::GitRemote {
            id: ProviderId::new(n),
            name: name.into(),
            remote: format!("https://example.invalid/repo-{n}.git"),
            mirror_root: self.0.join("caches"),
            reference: Some("refs/heads/main".into()),
        };
        LibraryConnections {
            connections: vec![
                LibraryConnection::LocalFolder {
                    id: ProviderId::new(1),
                    name: "Samples".into(),
                    root: self.0.join("samples"),
                },
                git(2, "Film"),
                git(3, "Band"),
            ],
            last_selected_id: Some(ProviderId::new(2)),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn connection_settings_roundtrip_keeps_three_ids_after_reorder_and_rename() {
    let f = Fixture::new();
    let cfg = f.0.join("user");
    assert!(LibraryConnections::load(&cfg).unwrap().is_none());
    assert!(!cfg.exists());
    let rows = f.rows();
    rows.save(&cfg).unwrap();
    drop(rows);
    let mut rows = LibraryConnections::load(&cfg).unwrap().unwrap();
    rows.connections.swap(0, 2);
    let LibraryConnection::GitRemote { name, .. } = &mut rows.connections[1] else {
        panic!("Git row")
    };
    *name = "Film FX".into();
    rows.save(&cfg).unwrap();
    drop(rows);
    let mut read = LibraryConnections::load(&cfg).unwrap().unwrap();
    assert_eq!(
        read.connections
            .iter()
            .map(LibraryConnection::id)
            .collect::<Vec<_>>(),
        [ProviderId::new(3), ProviderId::new(2), ProviderId::new(1)]
    );
    assert_eq!(read.connections[1].name(), "Film FX");
    assert_eq!(read.selected_id(), Some(ProviderId::new(2)));
    read.connections.remove(1);
    read.save(&cfg).unwrap();
    assert_eq!(
        LibraryConnections::load(&cfg)
            .unwrap()
            .unwrap()
            .selected_id(),
        None
    );
    assert!(!f.0.join("caches").exists());
    assert!(!f.0.join("samples").exists());
    assert_eq!(fs::read_dir(cfg).unwrap().count(), 1);
}

#[test]
fn connection_settings_preserve_unknown_or_corrupt_files_and_redact_errors() {
    let f = Fixture::new();
    let file = f.0.join(FILE_NAME);
    let rows = f.rows();
    for (bad, expected) in [
        (
            r#"{"schema":23,"newField":"PRIVATE_SENTINEL"}"#,
            SettingsError::UnknownSchema,
        ),
        (
            r#"{"schema":1,"connections":"PRIVATE_SENTINEL"}"#,
            SettingsError::InvalidFile,
        ),
        (
            r#"{"schema":1,"connections":[],"password":"PRIVATE_SENTINEL"}"#,
            SettingsError::InvalidFile,
        ),
        ("{", SettingsError::InvalidFile),
    ] {
        fs::write(&file, bad).unwrap();
        assert_eq!(LibraryConnections::load(&f.0).err(), Some(expected));
        assert_eq!(rows.save(&f.0), Err(expected));
        assert_eq!(fs::read_to_string(&file).unwrap(), bad);
    }
    fs::remove_file(&file).unwrap();
    rows.save(&f.0).unwrap();
    let kept = fs::read(&file).unwrap();
    for bad in [
        "https://user:PRIVATE_SENTINEL@example.invalid/repo",
        "https://example.invalid/r?token=PRIVATE_SENTINEL",
        "/offline/local?token=PRIVATE_SENTINEL",
        "ssh://git@example.invalid/r#PRIVATE_SENTINEL",
        "https://example.invalid/r\nPRIVATE_SENTINEL",
    ] {
        let mut candidate = rows.clone();
        let LibraryConnection::GitRemote { remote, .. } = &mut candidate.connections[1] else {
            panic!("Git row")
        };
        *remote = bad.into();
        let error = candidate.save(&f.0).unwrap_err();
        assert_eq!(
            error,
            SettingsError::InvalidRow(1, "invalid or credential-bearing Git remote")
        );
        assert!(!format!("{error:?}").contains("PRIVATE_SENTINEL"));
        assert_eq!(fs::read(&file).unwrap(), kept);
    }
}

#[test]
fn connection_settings_reject_identity_rebinding_duplicates_and_invalid_paths() {
    let f = Fixture::new();
    let rows = f.rows();
    rows.save(&f.0).unwrap();
    let file = f.0.join(FILE_NAME);
    let kept = fs::read(&file).unwrap();
    let mut candidate = rows.clone();
    candidate.connections.push(candidate.connections[0].clone());
    assert_eq!(
        candidate.save(&f.0),
        Err(SettingsError::InvalidRow(3, "duplicate connection ID"))
    );
    let mut candidate = rows.clone();
    let LibraryConnection::LocalFolder { name, root, .. } = &mut candidate.connections[0] else {
        panic!("local")
    };
    *name = "Film".into();
    *root = f.0.join("elsewhere");
    assert_eq!(
        candidate.save(&f.0),
        Err(SettingsError::InvalidRow(1, "duplicate display name"))
    );
    let LibraryConnection::LocalFolder { name, .. } = &mut candidate.connections[0] else {
        unreachable!()
    };
    *name = "New source".into();
    assert_eq!(
        candidate.save(&f.0),
        Err(SettingsError::InvalidRow(
            0,
            "changed source requires a new ID"
        ))
    );
    let LibraryConnection::GitRemote { mirror_root, .. } = &mut candidate.connections[1] else {
        unreachable!()
    };
    *mirror_root = f.0.join("mirrors/../outside");
    assert_eq!(
        candidate.save(&f.0),
        Err(SettingsError::InvalidRow(1, "invalid mirror root"))
    );
    let mut candidate = rows;
    let LibraryConnection::GitRemote { reference, .. } = &mut candidate.connections[1] else {
        unreachable!()
    };
    *reference = Some("--bad".into());
    assert_eq!(
        candidate.save(&f.0),
        Err(SettingsError::InvalidRow(1, "invalid Git reference"))
    );
    assert_eq!(fs::read(&file).unwrap(), kept);
}
