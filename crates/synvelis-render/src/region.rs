//! Region delivery v1. Immutable input, verified ordinary WAV publications
//! and a create-new manifest as the only completion marker.
use crate::{
    ExportJob, ExportRequest, FrameInterval, OfflineRenderSupport, RenderSnapshot, TailPolicy,
    delivery::DeliveryRecipe, export_delivery, preflight::preflight_delivery,
};
use ruviform_audio_core::SampleFormat;
use ruviform_io_file::{Durability, PublishMode, PublishOptions, StagedFile};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use synvelis_player::{EngineConfig, resolver::canonical_format};
use synvelis_project::{CueId, snapshot::ContentDigest};

/// Chosen immutable cue and take identity; never interpreted as a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct RegionItem {
    /// Must be a range cue in the snapshot.
    pub cue_id: CueId,
    /// Output disambiguator for this frozen take, not a branch switch.
    pub variant_id: u64,
    /// Expected absolute half-open project frames. Validated against the cue.
    pub range: FrameInterval,
    /// Optional absolute loop in the same coordinates.
    pub loop_range: Option<FrameInterval>,
}

impl RegionItem {
    fn name(self) -> String {
        format!("{}-{:016x}.wav", self.cue_id, self.variant_id)
    }
    fn loop_body(self) -> Result<Option<FrameInterval>, RegionFailure> {
        self.loop_range
            .map(|v| {
                if v.start < self.range.start || v.end > self.range.end || v.end <= v.start {
                    return Err(RegionFailure::Invalid);
                }
                Ok(FrameInterval {
                    start: v.start - self.range.start,
                    end: v.end - self.range.start,
                })
            })
            .transpose()
    }
}

/// Fixed S16 master mix at one rate/layout. V1 supports known tails only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegionRecipe {
    /// Sample rate for every file and loop endpoint.
    pub rate: u32,
    /// Master tap channels (mono or stereo).
    pub channels: u16,
    /// Extra emitted frames; loops must remain inside the body.
    pub tail_frames: u64,
    /// Explicit format/timing and deterministic dither choice.
    pub delivery: DeliveryRecipe,
}

/// Proof for one published file, available even if the next file fails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegionFile {
    /// Source marker identity.
    pub cue_id: CueId,
    /// Immutable variant id.
    pub variant_id: u64,
    /// Relative leaf name, always generated.
    pub name: String,
    /// Absolute body frames, excluding tail.
    pub range: FrameInterval,
    /// Loop within that body, relative to file start and exclusive at end.
    pub loop_body: Option<FrameInterval>,
    /// File frames, including any explicit tail.
    pub emitted: u64,
    /// PCM wire bytes only.
    pub pcm_sha256: [u8; 32],
    /// Entire container.
    pub file_sha256: [u8; 32],
}

/// Why this job did not publish a complete manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionFailure {
    /// Invalid IDs, settings, ranges, loop or missing input.
    Invalid,
    /// Snapshot, destination, previous receipt or hash changed.
    Mismatch,
    /// Output path is not dedicated to this batch or is already complete.
    Occupied,
    /// A read/write failed.
    Storage,
    /// Render/verification failed.
    Render,
    /// Caller cancelled.
    Cancelled,
}

/// An incomplete result can be passed back to resume. The proof is opaque:
/// callers cannot synthesize a partial completion by listing filenames.
#[derive(Debug, Clone)]
pub struct RegionReceipt {
    pin: ContentDigest,
    root: PathBuf,
    files: Vec<RegionFile>,
    error: Option<RegionFailure>,
}

impl RegionReceipt {
    /// Completed and revalidated files, in progress order.
    #[must_use]
    pub fn files(&self) -> &[RegionFile] {
        &self.files
    }
    /// None only after the final manifest commit.
    #[must_use]
    pub const fn failure(&self) -> Option<RegionFailure> {
        self.error
    }
}

/// A batch plan is pinned to one serialized project, revision, source
/// identities, recipe and ordered list of cue windows.
#[derive(Debug)]
pub struct RegionBatchV1 {
    snapshot: ContentDigest,
    pin: ContentDigest,
    recipe: RegionRecipe,
    items: Vec<RegionItem>,
}

fn identify(snapshot: &RenderSnapshot) -> Result<ContentDigest, RegionFailure> {
    let source_pins: BTreeMap<_, _> = snapshot
        .project
        .sources
        .iter()
        .map(|(id, s)| (*id, s.content_digest.clone()))
        .collect();
    if snapshot.ids.source_digests != source_pins
        || snapshot.ids.tempo_revision != snapshot.project.tempo_map.revision
    {
        return Err(RegionFailure::Mismatch);
    }
    let data = serde_json::to_vec(&(
        "snapshot/v1",
        snapshot.ids.live_revision,
        snapshot.ids.saved_revision,
        &snapshot.project,
    ))
    .map_err(|_| RegionFailure::Invalid)?;
    Ok(ContentDigest::sha256(&data))
}

fn file_hash(path: &Path) -> Result<[u8; 32], RegionFailure> {
    let info = fs::symlink_metadata(path).map_err(|_| RegionFailure::Storage)?;
    if !info.is_file() {
        return Err(RegionFailure::Mismatch);
    }
    let mut file = File::open(path).map_err(|_| RegionFailure::Storage)?;
    let mut data = vec![0u8; 65536];
    let mut hash = Sha256::new();
    loop {
        let n = file.read(&mut data).map_err(|_| RegionFailure::Storage)?;
        if n == 0 {
            break;
        }
        hash.update(&data[..n]);
    }
    Ok(hash.finalize().into())
}

impl RegionBatchV1 {
    /// Bind stable cue identities to sorted, exact half-open intervals.
    ///
    /// # Errors
    /// No files are touched on invalid cue geometry, unsupported profile,
    /// duplicate key, missing mapping or time overflow.
    pub fn prepare(
        snapshot: &RenderSnapshot,
        recipe: RegionRecipe,
        mut items: Vec<RegionItem>,
    ) -> Result<Self, RegionFailure> {
        if items.is_empty() || !(1..=2).contains(&recipe.channels) || recipe.rate == 0 {
            return Err(RegionFailure::Invalid);
        }
        let projected = snapshot
            .project
            .project_cues(recipe.rate, 0..i64::MAX)
            .map_err(|_| RegionFailure::Invalid)?;
        let ranges: BTreeMap<_, _> = projected.into_iter().map(|p| (p.id, p)).collect();
        items.sort_unstable_by_key(|i| (i.cue_id, i.variant_id));
        let mut names = BTreeSet::new();
        for item in &items {
            let cue = ranges.get(&item.cue_id).ok_or(RegionFailure::Invalid)?;
            if !names.insert(item.name())
                || item.range.end <= item.range.start
                || u64::try_from(cue.start).ok() != Some(item.range.start)
                || cue.end.and_then(|e| u64::try_from(e).ok()) != Some(item.range.end)
                || item.range.end.checked_add(recipe.tail_frames).is_none()
            {
                return Err(RegionFailure::Invalid);
            }
            item.loop_body()?;
        }
        let snapshot = identify(snapshot)?;
        let data = serde_json::to_vec(&("region-batch/s16/v1", snapshot, &recipe, &items))
            .map_err(|_| RegionFailure::Invalid)?;
        Ok(Self {
            snapshot,
            pin: ContentDigest::sha256(&data),
            recipe,
            items,
        })
    }

    fn request(&self, item: RegionItem, root: &Path) -> ExportRequest {
        ExportRequest {
            engine: EngineConfig {
                sample_rate: self.recipe.rate,
                channels: self.recipe.channels,
                block_frames: 1024,
            },
            range_start: item.range.start,
            range_end: item.range.end,
            tail: Some(TailPolicy::Known(self.recipe.tail_frames)),
            preroll: 0,
            destination: root.join(item.name()),
            replace_existing: false,
            wire_format: SampleFormat::S16,
            inserts: vec![],
            max_block: 1024,
            clip_support: OfflineRenderSupport::Verified,
            plugin_state: None,
        }
    }

    fn check_root(&self, receipt: &RegionReceipt) -> Result<(), RegionFailure> {
        if receipt.pin != self.pin || receipt.files.len() > self.items.len() {
            return Err(RegionFailure::Mismatch);
        }
        let info = fs::symlink_metadata(&receipt.root).map_err(|_| RegionFailure::Storage)?;
        if !info.is_dir() {
            return Err(RegionFailure::Occupied);
        }
        let entries = fs::read_dir(&receipt.root).map_err(|_| RegionFailure::Storage)?;
        let mut names = BTreeSet::new();
        for entry in entries {
            names.insert(entry.map_err(|_| RegionFailure::Storage)?.file_name());
        }
        for (item, file) in self.items.iter().zip(&receipt.files) {
            if item.name() != file.name
                || !names.remove(std::ffi::OsStr::new(&file.name))
                || file_hash(&receipt.root.join(&file.name))? != file.file_sha256
            {
                return Err(RegionFailure::Mismatch);
            }
        }
        if !names.is_empty() {
            return Err(RegionFailure::Occupied);
        }
        Ok(())
    }

    fn begin(
        &self,
        snapshot: &RenderSnapshot,
        receipt: &RegionReceipt,
    ) -> Result<(), RegionFailure> {
        if identify(snapshot)? != self.snapshot {
            return Err(RegionFailure::Mismatch);
        }
        self.check_root(receipt)?;
        let sources: BTreeSet<_> = snapshot
            .project
            .clips
            .values()
            .filter(|clip| !clip.muted)
            .map(|clip| clip.source_id)
            .collect();
        for id in sources {
            let fmt = canonical_format(&snapshot.project, id, &snapshot.media_root)
                .map_err(|_| RegionFailure::Invalid)?;
            if fmt.sample_rate.get() != self.recipe.rate {
                return Err(RegionFailure::Invalid);
            }
        }
        for &item in self.items.iter().skip(receipt.files.len()) {
            preflight_delivery(
                snapshot,
                &self.request(item, &receipt.root),
                None,
                &self.recipe.delivery,
            )
            .map_err(|_| RegionFailure::Invalid)?;
        }
        Ok(())
    }

    /// Render into the caller's empty directory, or resume only an earlier
    /// verified prefix. The callback can cancel before the next publication.
    /// Success is **only** the final create-new manifest, never directory presence.
    #[must_use]
    pub fn run(
        &self,
        snapshot: &RenderSnapshot,
        root: &Path,
        resume: Option<&RegionReceipt>,
        job: &ExportJob,
        mut on_file: impl FnMut(&RegionFile),
    ) -> RegionReceipt {
        let mut receipt = RegionReceipt {
            pin: self.pin,
            root: root.to_owned(),
            files: vec![],
            error: None,
        };
        if let Some(previous) = resume {
            if previous.pin != self.pin || previous.root != root || previous.error.is_none() {
                receipt.error = Some(RegionFailure::Mismatch);
                return receipt;
            }
            receipt.files.clone_from(&previous.files);
        }
        let result = (|| {
            self.begin(snapshot, &receipt)?;
            for item in self.items.iter().copied().skip(receipt.files.len()) {
                if job.cancel.is_cancelled() {
                    return Err(RegionFailure::Cancelled);
                }
                let req = self.request(item, root);
                let result = export_delivery(snapshot, &req, self.recipe.delivery.clone(), job);
                let Some(evidence) = result.evidence else {
                    return Err(if job.cancel.is_cancelled() {
                        RegionFailure::Cancelled
                    } else {
                        RegionFailure::Render
                    });
                };
                let file = RegionFile {
                    cue_id: item.cue_id,
                    variant_id: item.variant_id,
                    name: item.name(),
                    range: item.range,
                    loop_body: item.loop_body()?,
                    emitted: evidence.layout.frames,
                    pcm_sha256: evidence.pcm_sha256,
                    file_sha256: file_hash(&req.destination)?,
                };
                on_file(&file);
                receipt.files.push(file);
            }
            self.check_root(&receipt)?;
            if job.cancel.is_cancelled() {
                return Err(RegionFailure::Cancelled);
            }
            self.commit(&receipt)
        })();
        receipt.error = result.err();
        receipt
    }

    fn commit(&self, receipt: &RegionReceipt) -> Result<(), RegionFailure> {
        #[derive(Serialize)]
        struct Manifest<'a> {
            version: u32,
            snapshot: ContentDigest,
            pin: ContentDigest,
            recipe: RegionRecipe,
            files: &'a [RegionFile],
        }
        let m = Manifest {
            version: 1,
            snapshot: self.snapshot,
            pin: self.pin,
            recipe: self.recipe.clone(),
            files: &receipt.files,
        };
        let mut tmp = StagedFile::create(receipt.root.join("regions-v1.json"))
            .map_err(|_| RegionFailure::Storage)?;
        let bytes = serde_json::to_vec(&m).map_err(|_| RegionFailure::Storage)?;
        tmp.write_all(&bytes).map_err(|_| RegionFailure::Storage)?;
        tmp.seal()
            .publish(PublishOptions::new(
                PublishMode::CreateNew,
                Durability::FileSync,
            ))
            .map_err(|_| RegionFailure::Storage)?;
        Ok(())
    }
}
