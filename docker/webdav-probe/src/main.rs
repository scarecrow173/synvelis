//! 実 WebDAV から WAV を Verified Import し、サーバ停止後に再生を検証する。
//! 実行順序と環境変数は `docker/verify.sh` と `docker/README.md` を参照。

use std::env;
use std::error::Error;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use ruviform_media_reader::PrefetchConfig;
use synvelis_library::{
    AssetProvider, Availability, BrowseRequest, BrowseScope, ByteRange, CredentialKey,
    CredentialResolver, EntryKind, FilterSpec, ImportTarget, OpaqueCredential, PinProof,
    PreconditionKind, PrincipalId, ProviderContext, ProviderError, ProviderErrorKind, ProviderId,
    RemoteAssetRef, SortSpec, StrongRevisionToken, TlsTrust, WebDavConfig, WebDavProvider,
    WebDavUrl,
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

/// env で与えた `Authorization` header 値をそのまま返す最小の
/// `CredentialResolver`。アプリ層の OS credential store とは別に、
/// probe は env 由来の固定値を key に束ねるだけでよい。
struct StaticResolver(String);

impl CredentialResolver for StaticResolver {
    fn resolve(&self, key: &CredentialKey) -> Result<OpaqueCredential, ProviderError> {
        Ok(OpaqueCredential::new(key.clone(), self.0.clone()))
    }
}

fn required_env(name: &str) -> Result<String, Box<dyn Error>> {
    env::var(name).map_err(|_| {
        format!("{name} is not set — `set -a && . docker/.env && set +a` してから実行する").into()
    })
}

fn online(scratch: &Path) -> Result<(), Box<dyn Error>> {
    let url_text = env::var("WEBDAV_URL").unwrap_or_else(|_| "https://localhost:8443".to_owned());
    let root = env::var("WEBDAV_ROOT").unwrap_or_else(|_| "/library".to_owned());
    let ca_path = env::var("WEBDAV_CA").unwrap_or_else(|_| "docker/webdav/certs/ca.crt".to_owned());
    let user = required_env("WEBDAV_USER")?;
    let password = required_env("WEBDAV_PASSWORD")?;

    let ca_pem = fs::read(&ca_path)
        .map_err(|e| format!("cannot read CA pem {ca_path}: {e} — compose up を先に実行する"))?;
    let trust = TlsTrust::from_pem(&ca_pem)?;

    let mut config = WebDavConfig::new(WebDavUrl::parse(&url_text)?);
    config.root_path = root.clone();
    config.credential_key = Some(CredentialKey::new("synvelis-webdav-docker")?);
    let provider = WebDavProvider::new(ProviderId::new(0x633), config)?;

    let authorization = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
    );
    let mut cx = ProviderContext::new(PrincipalId::new("webdav-probe")?);
    cx.tls = Some(trust);
    cx.credentials = Some(Arc::new(StaticResolver(authorization.clone())));

    let caps = provider.capabilities(None);
    println!(
        "[probe] capabilities: browse={:?} stat={:?} pin={:?} range_read={:?} preview={:?} access={:?}",
        caps.browse, caps.stat, caps.pin, caps.range_read, caps.preview, caps.access
    );

    let req = BrowseRequest {
        scope: BrowseScope::Root,
        page_limit: 64,
        cursor: None,
        sort: SortSpec::default(),
        filter: FilterSpec::default(),
    };
    let page = provider.browse(&req, &cx)?;
    println!(
        "[probe] browse root: {} entries coverage={:?}",
        page.entries.len(),
        page.coverage
    );
    for e in &page.entries {
        println!("[probe]   {:?} {} ({})", e.kind, e.display_name, e.locator);
    }

    let asset = page
        .entries
        .iter()
        .find(|e| e.kind == EntryKind::Asset && e.display_name == FIXTURE)
        .ok_or("browse に再生検証用 WAV がない")?;
    let aref = RemoteAssetRef {
        provider: provider.id(),
        locator: asset.locator.clone(),
    };

    let stat = provider.stat(&aref, &cx)?;
    println!(
        "[probe] stat {}: availability={:?} byte_len={:?}",
        aref.locator, stat.availability, stat.facts.byte_len
    );
    let fixture = wav_pcm16(CHANNELS, SAMPLE_RATE, FIXTURE_FRAMES);
    let fixture_len = u64::try_from(fixture.len())?;
    if stat.availability != Availability::Available
        || stat.facts.byte_len.value() != Some(&fixture_len)
    {
        return Err("WAV の stat が fixture と一致しない".into());
    }

    let pin = provider.pin(&aref, &cx)?;
    let validator = match &pin.proof {
        PinProof::ConditionalStrong {
            token:
                StrongRevisionToken::StrongValidator {
                    validator,
                    precondition: PreconditionKind::IfMatch,
                },
        } if validator.starts_with('"') && validator.ends_with('"') => validator,
        other => {
            return Err(format!(
                "webdav pin must be ConditionalStrong/StrongValidator, got {other:?}"
            )
            .into());
        }
    };
    if pin.expected_size != Some(fixture_len) {
        return Err("pin のサイズが WAV fixture と一致しない".into());
    }
    println!(
        "[probe] pin: ConditionalStrong/StrongValidator etag={validator} precondition=IfMatch bytes={fixture_len}",
    );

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
    let pv_receipt = pv
        .completion
        .take()
        .ok_or("open_preview stream did not finish")??;
    if pv_receipt.bytes_read != 16 || preview != fixture[..16] {
        return Err("open_preview の先頭 16 bytes が WAV fixture と一致しない".into());
    }
    println!(
        "[probe] open_preview range 0..16: {} bytes",
        pv_receipt.bytes_read
    );

    // negative: 誤った credential は server が 401 で拒否し、
    // provider は認証系の kind で Err を返すはず。
    let mut bad_cx = ProviderContext::new(PrincipalId::new("webdav-probe")?);
    bad_cx.tls = Some(TlsTrust::from_pem(&ca_pem)?);
    bad_cx.credentials = Some(Arc::new(StaticResolver(format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}-wrong"))
    ))));
    match provider.browse(&req, &bad_cx) {
        Err(e) if e.kind() == ProviderErrorKind::AuthExpired => {
            println!("[probe] bad credential rejected: kind={:?}", e.kind());
        }
        Err(e) => return Err(format!("誤 credential の拒否理由が異なる: {:?}", e.kind()).into()),
        Ok(_) => return Err("誤った credential が受理された".into()),
    }

    // negative: サーバ証明書の署名 CA と無関係な foreign CA を
    // anchor にした TLS は検証失敗（TlsVerification）するはず。
    let foreign_path = env::var("WEBDAV_FOREIGN_CA")
        .unwrap_or_else(|_| "docker/webdav/certs/ca-foreign.crt".to_owned());
    let foreign_pem = fs::read(&foreign_path)
        .map_err(|e| format!("cannot read foreign CA pem {foreign_path}: {e}"))?;
    let mut foreign_cx = ProviderContext::new(PrincipalId::new("webdav-probe")?);
    foreign_cx.tls = Some(TlsTrust::from_pem(&foreign_pem)?);
    foreign_cx.credentials = Some(Arc::new(StaticResolver(authorization)));
    match provider.browse(&req, &foreign_cx) {
        Err(e) if e.kind() == ProviderErrorKind::TlsVerification => {
            println!("[probe] foreign CA rejected: kind={:?}", e.kind());
        }
        Err(e) => return Err(format!("foreign CA の拒否理由が異なる: {:?}", e.kind()).into()),
        Ok(_) => return Err("foreign CA が受理された".into()),
    }

    Ok(())
}

fn new_controller() -> ProjectController {
    ProjectController::new(
        Project::new(ProjectId::new(90), "WebDAV playback"),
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

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [mode, scratch] = args.as_slice() else {
        return Err("使用法: synvelis-webdav-probe <online|offline> <scratch-dir>".into());
    };
    if mode == "online" {
        online(Path::new(scratch))?;
        println!("PROBE ONLINE PASS");
    } else if mode == "offline" {
        offline(Path::new(scratch))?;
        println!("PROBE OFFLINE PASS");
    } else {
        return Err("phase は online または offline を指定する".into());
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("PROBE FAIL: {e}");
        std::process::exit(1);
    }
}
