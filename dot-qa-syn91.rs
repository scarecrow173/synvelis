//! Temporary QA: actual Git HTTP transport, immutable source and offline PCM.

use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use ruviform_media_reader::PrefetchConfig;
use synvelis_app::{AssetCredentialResolver, CredentialEntryState, encode_credential_envelope};
#[cfg(windows)]
use synvelis_app::{CREDENTIAL_STORE_SERVICE, credential_store_user};
use synvelis_library::{
    AssetProvider, Availability, BrowseRequest, BrowseScope, ByteRange, CredentialKey, EntryKind,
    FilterSpec, GitRemoteConfig, GitRemoteProvider, GitRemoteUrl, ImportTarget, MirrorMode,
    PinProof, PrincipalId, ProviderContext, ProviderErrorKind, ProviderId, RemoteAssetRef, SortSpec,
};
use synvelis_player::fixture::{fixture_sample_f32, wav_pcm16};
use synvelis_player::lowering::{EngineConfig, lower};
use synvelis_player::resolver::prepare;
use synvelis_player::{
    HeadlessDriver, PinnedVerifiedImportRequest, PumpPolicy, import_verified_pinned,
};
use synvelis_project::{
    ClipExtent, ClipPlacement, ClipPlayback, Command, CounterIdGenerator, DirectoryBundleStore,
    MediaDuration, MediaTimeValue, PlaybackMapping, Project, ProjectController, ProjectId,
    ProjectOp, SourceFrame, SourceRange, SourceState, TimeAnchor,
};

const FIXTURE: &str = "verified-playback.wav";
const FIXTURE_FRAMES: usize = 1_024;
const SAMPLE_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;
const CLIP_START: usize = 64;
const CLIP_FRAMES: usize = 700;
const SOURCE_START: usize = 13;
const BLOCK_FRAMES: usize = 256;
const BLOCKS: usize = 6;

fn required_env(name: &str) -> Result<String, Box<dyn Error>> {
    env::var(name).map_err(|_| {
        format!("{name} is not set in disposable fixture").into()
    })
}

fn arg_text<'a>(arg: &'a OsString, what: &str) -> Result<&'a str, Box<dyn Error>> {
    arg.to_str()
        .ok_or_else(|| format!("{what} must be valid UTF-8").into())
}

fn git_provider(key: &CredentialKey, mirror: &Path, reference: &str) -> Result<GitRemoteProvider, Box<dyn Error>> {
    let mut config = GitRemoteConfig::new(GitRemoteUrl::parse(&required_env("GIT_QA_URL")?)?, mirror);
    config.reference = reference.to_owned();
    config.credential_key = Some(key.clone());
    Ok(GitRemoteProvider::new(ProviderId::new(0x633), config))
}

fn production_context() -> Result<ProviderContext, Box<dyn Error>> {
    let mut cx = ProviderContext::new(PrincipalId::new("git-probe")?);
    cx.credentials = Some(Arc::new(AssetCredentialResolver::system()));
    Ok(cx)
}

fn browse_request() -> BrowseRequest {
    BrowseRequest {
        scope: BrowseScope::Root,
        page_limit: 64,
        cursor: None,
        sort: SortSpec::default(),
        filter: FilterSpec::default(),
    }
}

#[cfg(windows)]
fn write_credential_entry(key: &CredentialKey, payload: &str) -> Result<(), Box<dyn Error>> {
    let user = credential_store_user(key);
    let entry = keyring::Entry::new(CREDENTIAL_STORE_SERVICE, &user)?;
    entry.set_password(payload)?;
    Ok(())
}

#[cfg(not(windows))]
fn write_credential_entry(_key: &CredentialKey, _payload: &str) -> Result<(), Box<dyn Error>> {
    Err("production credential store backend is unsupported on this platform".into())
}

#[cfg(windows)]
fn delete_credential_entry(key: &CredentialKey) -> Result<bool, Box<dyn Error>> {
    let user = credential_store_user(key);
    let entry = keyring::Entry::new(CREDENTIAL_STORE_SERVICE, &user)?;
    match entry.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[cfg(not(windows))]
fn delete_credential_entry(_key: &CredentialKey) -> Result<bool, Box<dyn Error>> {
    Err("production credential store backend is unsupported on this platform".into())
}

fn provision_credential(key_text: &str, secret_kind: &str) -> Result<(), Box<dyn Error>> {
    let key = CredentialKey::new(key_text)?;
    let user = required_env("GIT_QA_USER")?;
    let password = match secret_kind {
        "correct" => required_env("GIT_QA_PASSWORD")?,
        "wrong" => format!("{}-wrong", required_env("GIT_QA_PASSWORD")?),
        other => {
            return Err(format!("secret kind は correct または wrong を指定する: {other}").into());
        }
    };
    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
    );
    let envelope = encode_credential_envelope(CredentialEntryState::Active, None, &authorization)?;
    write_credential_entry(&key, &envelope)?;
    println!(
        "[probe] credential provisioned: key={} state=active secret={secret_kind}",
        key.as_str()
    );
    Ok(())
}

fn revoke_credential(key_text: &str) -> Result<(), Box<dyn Error>> {
    let key = CredentialKey::new(key_text)?;
    let envelope =
        encode_credential_envelope(CredentialEntryState::Revoked, None, "Basic revoked")?;
    write_credential_entry(&key, &envelope)?;
    println!(
        "[probe] credential provisioned: key={} state=revoked",
        key.as_str()
    );
    Ok(())
}

fn cleanup_credentials(key_args: &[OsString]) -> Result<(), Box<dyn Error>> {
    if key_args.is_empty() {
        return Err("credential-cleanup には少なくとも 1 つの key が必要".into());
    }
    let mut failures = Vec::new();
    for arg in key_args {
        let key_text = arg_text(arg, "credential key")?;
        match CredentialKey::new(key_text)
            .map_err(Box::<dyn Error>::from)
            .and_then(|key| delete_credential_entry(&key))
        {
            Ok(true) => println!("[probe] credential cleanup: key={key_text} state=deleted"),
            Ok(false) => {
                println!("[probe] credential cleanup: key={key_text} state=already-absent")
            }
            Err(e) => {
                println!("[probe] credential cleanup: key={key_text} state=failed");
                failures.push(format!("{key_text}: {e}"));
            }
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("credential cleanup failed: {}", failures.join("; ")).into())
    }
}

fn credential_check(key_text: &str, expected: &str, mirror: &Path) -> Result<(), Box<dyn Error>> {
    match expected {
        "success" | "credential-missing" | "auth-expired" | "unsupported" => {}
        other => {
            return Err(format!(
                "expected は success/credential-missing/auth-expired/unsupported を指定する: {other}"
            )
            .into());
        }
    }
    let key = CredentialKey::new(key_text)?;
    let provider = git_provider(&key, mirror, "HEAD")?;
    let cx = production_context()?;
    let actual = match provider.browse(&browse_request(), &cx) {
        Ok(_) => "success",
        Err(e) => match e.kind() {
            ProviderErrorKind::CredentialMissing => "credential-missing",
            ProviderErrorKind::AuthExpired => "auth-expired",
            ProviderErrorKind::CredentialStoreUnavailable if !cfg!(windows) => "unsupported",
            other => {
                return Err(format!(
                    "credential check が予期しない provider error を返した: {other:?}"
                )
                .into());
            }
        },
    };
    if actual != expected {
        return Err(
            format!("credential check mismatch: expected={expected} actual={actual}").into(),
        );
    }
    println!("[probe] credential check: expected={expected} actual={actual}");
    Ok(())
}

fn online(scratch: &Path, key_text: &str) -> Result<(), Box<dyn Error>> {
    let key = CredentialKey::new(key_text)?;
    let commit_a = required_env("GIT_QA_COMMIT_A")?;
    let commit_b = required_env("GIT_QA_COMMIT_B")?;
    let blob_a = required_env("GIT_QA_BLOB_A")?;
    let blob_b = required_env("GIT_QA_BLOB_B")?;
    assert_ne!(commit_a, commit_b);
    assert_ne!(blob_a, blob_b);

    let provider = git_provider(&key, &scratch.join("mirror-a"), &commit_a)?;
    let latest = git_provider(&key, &scratch.join("mirror-head"), "HEAD")?;
    let cx = production_context()?;
    assert_eq!(provider.git_info(&cx)?.mirror_mode, MirrorMode::Partial);
    assert_eq!(latest.git_info(&cx)?.mirror_mode, MirrorMode::Partial);
    let req = browse_request();
    let find = |provider: &GitRemoteProvider| -> Result<RemoteAssetRef, Box<dyn Error>> {
        let page = provider.browse(&req, &cx)?;
        let asset = page.entries.iter().find(|e| e.kind == EntryKind::Asset && e.display_name == FIXTURE)
            .ok_or("selected WAV absent from real Git tree")?;
        Ok(RemoteAssetRef { provider: provider.id(), locator: asset.locator.clone() })
    };
    let aref = find(&provider)?;
    let latest_ref = find(&latest)?;
    let stat = provider.stat(&aref, &cx)?;
    let fixture = wav_pcm16(CHANNELS, SAMPLE_RATE, FIXTURE_FRAMES);
    let fixture_len = u64::try_from(fixture.len())?;
    assert_eq!(stat.availability, Availability::Available);
    assert_eq!(stat.facts.byte_len.value(), Some(&fixture_len));
    let pin = provider.pin(&aref, &cx)?;
    let latest_pin = latest.pin(&latest_ref, &cx)?;
    let revision = |pin: &synvelis_library::PinnedAssetRef| match &pin.proof {
        PinProof::ImmutableObject { revision } => revision.as_str().to_owned(),
        other => panic!("expected immutable Git pin, got {other:?}"),
    };
    assert_eq!(revision(&pin), format!("commit:{commit_a}"));
    assert_eq!(revision(&latest_pin), format!("commit:{commit_b}"));
    assert_eq!(pin.object_identity.as_str(), format!("git-blob:{blob_a}"));
    assert_eq!(latest_pin.object_identity.as_str(), format!("git-blob:{blob_b}"));
    assert_eq!(pin.expected_size, Some(fixture_len));
    println!("[probe] Git smart HTTP Partial, pinned {commit_a}/{blob_a}, different HEAD {commit_b}/{blob_b}");
    let mut controller = new_controller();
    let target = clip_target(&mut controller)?;
    let out = import_verified_pinned(
        &mut controller,
        &provider,
        PinnedVerifiedImportRequest {
            pin,
            staging_root: scratch.join("staging"),
            media_root: scratch.join("media"),
            target: Some(target),
            import_id: None,
        },
        &cx,
    )?;
    let source = &controller.live().sources[&out.import.commit.source_id];
    let digest = out.import.content_digest.to_string();
    if out.import.source_state != SourceState::Imported
        || out.verified_revision.is_none()
        || source.state != SourceState::Verified
        || source.content_digest != digest
        || out.media.digest != digest
        || !digest.starts_with("sha256:")
        || out.media.byte_len != fixture_len
        || out.media.frames != u64::try_from(FIXTURE_FRAMES)?
        || out.media.channels != u32::from(CHANNELS)
        || out.media.sample_rate != SAMPLE_RATE
        || out.media.container != "wav"
        || out.media.codec != "pcm"
        || fs::read(&out.import.blob.destination)? != fixture
    {
        return Err("公開済み WAV または Verified Import の結果が期待値と一致しない".into());
    }
    println!(
        "[probe] verified import: digest={digest} bytes={fixture_len} decode=wav/pcm frames={} channels={} rate={} state={:?}->{:?}",
        out.media.frames,
        out.media.channels,
        out.media.sample_rate,
        out.import.source_state,
        source.state,
    );
    let mut store = DirectoryBundleStore::create(scratch.join("bundle"))?;
    controller.save(&mut store)?;
    println!("[probe] project saved");

    let mut pv = provider.open_preview(&aref, Some(ByteRange { offset: 0, len: 16 }), &cx)?;
    let mut preview = Vec::new();
    pv.reader.read_to_end(&mut preview)?;
    let pv_receipt = pv.completion.take().ok_or("preview stream incomplete")??;
    assert_eq!(pv_receipt.bytes_read, 16);
    assert_eq!(preview, fixture[..16]);
    let mut replacement = latest.open_pinned(&latest_pin, &cx)?;
    let mut new_bytes = Vec::new();
    replacement.reader.read_to_end(&mut new_bytes)?;
    assert_ne!(new_bytes, fixture);
    assert_eq!(new_bytes.len(), fixture.len());
    let receipt = replacement.completion.take().ok_or("fixed HEAD read incomplete")??;
    assert_eq!(receipt.bytes_read, fixture_len);
    println!("[probe] verified fixed commit import, distinct HEAD bytes and 16-byte preview");
    Ok(())
}

fn new_controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(90), "Git HTTP playback"),
        Box::new(CounterIdGenerator::new(1)),
    )
}

fn clip_target(controller: &mut ProjectController) -> Result<ImportTarget, Box<dyn Error>> {
    controller.apply(Command {
        expected_revision: controller.live_revision(),
        op: ProjectOp::AddTrack { name: "WAV".into() },
    })?;
    let track_id = *controller
        .live()
        .tracks
        .keys()
        .next()
        .ok_or("track がない")?;
    controller.apply(Command {
        expected_revision: controller.live_revision(),
        op: ProjectOp::AddLane { track_id },
    })?;
    let lane_id = *controller.live().lanes.keys().next().ok_or("lane がない")?;
    let clip_frames = i64::try_from(CLIP_FRAMES)?;
    let source_start = i64::try_from(SOURCE_START)?;
    Ok(ImportTarget {
        track_id,
        lane_id,
        placement: ClipPlacement {
            anchor: TimeAnchor::Absolute(MediaTimeValue::new(
                i64::try_from(CLIP_START)?,
                1,
                SAMPLE_RATE,
            )?),
            extent: ClipExtent::Absolute(MediaDuration::new(clip_frames, 1, SAMPLE_RATE)?),
        },
        playback: ClipPlayback {
            source_region: SourceRange::try_new(
                SourceFrame::new(source_start)?,
                SourceFrame::new(source_start + clip_frames)?,
            )?,
            mapping: PlaybackMapping::Natural,
        },
    })
}

fn offline(scratch: &Path) -> Result<(), Box<dyn Error>> {
    let mut controller = new_controller();
    controller.load(&DirectoryBundleStore::create(scratch.join("bundle"))?)?;
    let project = controller.live();
    if project.sources.len() != 1 {
        return Err("保存済みプロジェクトにソースが 1 件必要".into());
    }
    let (&source_id, source) = project.sources.iter().next().ok_or("ソースがない")?;
    if source.state != SourceState::Verified {
        return Err("保存済みソースが Verified ではない".into());
    }
    let prepared = prepare(
        project,
        source_id,
        &scratch.join("media"),
        &PrefetchConfig {
            block_frames: BLOCK_FRAMES,
            block_count: 8,
            channels: usize::from(CHANNELS),
            sample_rate: SAMPLE_RATE,
        },
    )?;
    let format = prepared.canonical;
    let engine = EngineConfig {
        sample_rate: SAMPLE_RATE,
        channels: CHANNELS,
        block_frames: BLOCK_FRAMES,
    };
    let lowered = lower(project, &|id| (id == source_id).then_some(format), &engine);
    let mut driver = HeadlessDriver::new(engine);
    driver.activate(&lowered, vec![prepared])?;
    let report = driver.run(BLOCKS, PumpPolicy::Every(1))?;
    let frames = BLOCK_FRAMES * BLOCKS;
    if report.pcm.len() != usize::from(CHANNELS) || report.pcm.iter().any(|p| p.len() != frames) {
        return Err("再生結果のチャンネル数またはフレーム数が期待値と一致しない".into());
    }
    for (ch, plane) in report.pcm.iter().enumerate() {
        for (frame, &sample) in plane.iter().enumerate() {
            let expected = if (CLIP_START..CLIP_START + CLIP_FRAMES).contains(&frame) {
                fixture_sample_f32(ch, SOURCE_START + frame - CLIP_START)
            } else {
                0.0
            };
            if sample != expected {
                return Err(format!(
                    "PCM 不一致: ch={ch} frame={frame} expected={expected} actual={sample}"
                )
                .into());
            }
        }
    }
    println!(
        "[probe] offline playback: digest={} state={:?} sample-exact {CHANNELS}ch x {frames} frames ({BLOCKS} blocks)",
        source.content_digest, source.state,
    );
    Ok(())
}

fn usage() -> &'static str {
    "使用法: synvelis-git-http-probe <online <scratch-dir> <credential-key>|offline <scratch-dir>|credential-provision <key> <correct|wrong>|credential-revoke <key>|credential-cleanup <key>...|credential-check <key> <success|credential-missing|auth-expired|unsupported> <mirror>>"
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let Some(mode) = args.first().and_then(|arg| arg.to_str()) else {
        return Err(usage().into());
    };
    match mode {
        "online" if args.len() == 3 => {
            online(Path::new(&args[1]), arg_text(&args[2], "credential key")?)?;
            println!("PROBE ONLINE PASS");
        }
        "offline" if args.len() == 2 => {
            offline(Path::new(&args[1]))?;
            println!("PROBE OFFLINE PASS");
        }
        "credential-provision" if args.len() == 3 => {
            provision_credential(
                arg_text(&args[1], "credential key")?,
                arg_text(&args[2], "secret kind")?,
            )?;
            println!("PROBE CREDENTIAL PROVISION PASS");
        }
        "credential-revoke" if args.len() == 2 => {
            revoke_credential(arg_text(&args[1], "credential key")?)?;
            println!("PROBE CREDENTIAL REVOKE PASS");
        }
        "credential-cleanup" if args.len() >= 2 => {
            cleanup_credentials(&args[1..])?;
            println!("PROBE CREDENTIAL CLEANUP PASS");
        }
        "credential-check" if args.len() == 4 => {
            credential_check(
                arg_text(&args[1], "credential key")?,
                arg_text(&args[2], "expected credential result")?,
                Path::new(&args[3]),
            )?;
            println!("PROBE CREDENTIAL CHECK PASS");
        }
        _ => return Err(usage().into()),
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("PROBE FAIL: {e}");
        std::process::exit(1);
    }
}
