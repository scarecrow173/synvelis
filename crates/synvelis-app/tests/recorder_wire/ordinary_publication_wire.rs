//! Actual ordinary recorder writer -> canonical publication integrity.
use super::*;
use synvelis_project::RecordingSessionId;

#[test]
#[allow(clippy::too_many_lines)] // One actual writer/publish/refusal/retry/Undo/Save lifecycle.
fn ordinary_finalized_raw_sha_mismatch_refuses_first_publication_and_allows_exact_retry() {
    for channels in [1_u32, 2] {
        let dir = tmp_dir(&format!("ordinary-finalized-sha-{channels}"));
        let bundle = dir.join("project");
        let media = bundle.join("media");
        let staging = dir.join("capture");
        let mut f = bundle_fixture();
        project_new(&mut f, &dir);
        seed_substrate(&f);
        let lane = first_lane(&f);
        let device = inject_device(&f, 2);
        let mut params = start_params(lane, &staging);
        params["targets"][0]["channels"] = json!(channels);
        params["streams"][0]["taps"][0]["channel_map"] = json!((0..channels).collect::<Vec<_>>());
        let start = ok(&mut f.rt, "syn.recorder.start", params);
        let id = RecordingSessionId::from_tagged(start["session_id"].as_str().unwrap()).unwrap();
        device.stream(0).lock().unwrap().deliver(512);
        ok(&mut f.rt, "syn.recorder.pump", json!({}));
        ok(&mut f.rt, "syn.recorder.stop", json!({}));
        let area = synvelis_recording::StagingArea::open(&staging, id).unwrap();
        let pcm = MockPcm { seed: 7 };
        let expected: Vec<u8> = (0..512_u64)
            .flat_map(|frame| (0..channels).flat_map(move |ch| pcm.sample(frame, ch).to_le_bytes()))
            .collect();
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), expected);
        let finalized_bytes = std::fs::read(area.finalized_path(0)).unwrap();
        let finalized: synvelis_recording::FinalizedSourceRef =
            serde_json::from_slice(&finalized_bytes).unwrap();
        let expected_sha = format!("sha256:{:x}", Sha256::digest(&expected));
        assert_eq!(
            finalized.verified_sha256.as_deref(),
            Some(expected_sha.as_str())
        );
        assert!(!area.canonical_path(0).exists());

        // Ordinary same-size storage corruption between finalize and first
        // canonical publication must not bless different PCM with the
        // prior immutable source provenance. Nothing is substituted or
        // silently repaired.
        let mut damaged = expected.clone();
        let mid = damaged.len() / 2;
        damaged[mid] ^= 1;
        std::fs::write(area.media_path(0), &damaged).unwrap();
        let baseline = with_live(&f, Clone::clone);
        let revision = f.svc.borrow().app().workspace().session().revision();
        let error = err(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(error.code, "service_error");
        assert!(format!("{error:?}").contains("raw PCM digest differs"));
        assert_eq!(with_live(&f, Clone::clone), baseline);
        assert_eq!(
            f.svc.borrow().app().workspace().session().revision(),
            revision
        );
        assert_eq!(recorder_status(&mut f)["state"], "stopped");
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), damaged);
        assert_eq!(
            std::fs::read(area.finalized_path(0)).unwrap(),
            finalized_bytes
        );
        assert!(!area.canonical_path(0).exists());
        assert!(
            synvelis_recording::read_commit_manifest(&area)
                .unwrap()
                .is_none()
        );
        let namespace = media.join("blobs/sha256");
        assert!(!namespace.exists() || std::fs::read_dir(namespace).unwrap().next().is_none());

        // Restore the actual known original; the same stopped session
        // now commits normally, never the damaged bytes.
        std::fs::write(area.media_path(0), &expected).unwrap();
        let committed = ok(&mut f.rt, "syn.recorder.commit", json!({}));
        assert_eq!(committed["outcome"], "applied");
        let manifest = synvelis_recording::read_commit_manifest(&area)
            .unwrap()
            .unwrap();
        let stream = &manifest.payload.streams[0];
        assert_eq!(
            stream.verified_sha256.as_deref(),
            Some(expected_sha.as_str())
        );
        let digest = stream.digest.clone();
        let source = with_live(&f, |p| {
            let record = &p.recording.applied_commits[&id];
            assert_eq!(record.take_ids.len(), 1);
            assert_eq!(record.source_ids.len(), 1);
            assert_eq!(record.clip_ids.len(), 1);
            let source = record.source_ids[0];
            assert_eq!(p.sources[&source].content_digest, digest);
            source
        });
        let blob = synvelis_player::open_blob_verified(&media, &digest).unwrap();
        let wav = std::fs::read(blob.path).unwrap();
        assert_eq!(recording_wav_pcm(&wav), expected);
        assert_eq!(digest, format!("sha256:{:x}", Sha256::digest(&wav)));
        ok(&mut f.rt, "syn.project.undo", json!({}));
        assert!(!with_live(&f, |p| p
            .recording
            .applied_commits
            .contains_key(&id)));
        ok(&mut f.rt, "syn.project.redo", json!({}));
        assert_eq!(
            with_live(&f, |p| p.recording.applied_commits[&id].source_ids.clone()),
            [source]
        );
        ok(&mut f.rt, "syn.project.save", json!({}));
        ok(
            &mut f.rt,
            "syn.project.open",
            json!({"path":bundle.to_string_lossy()}),
        );
        assert_eq!(
            with_live(&f, |p| p.sources[&source].content_digest.clone()),
            digest
        );
        assert_eq!(std::fs::read(area.media_path(0)).unwrap(), expected);
        assert_eq!(
            std::fs::read(area.finalized_path(0)).unwrap(),
            finalized_bytes
        );
    }
}
