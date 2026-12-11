//! Frozen render-input specification: the Synvelis-owned half of the
//! render contract. [`ExportRequest`] carries everything the export
//! needs that is *not* inside the project snapshot — range, tail
//! classification, preroll, destination, publish policy, output recipe
//! and the master-bus insert chain.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use ruviform_audio::render::OutputFacts;
use ruviform_audio::typed::OfflineRenderSupport;
use ruviform_audio_core::SampleFormat;
use ruviform_io_file::{PublishFailure, PublishOptions, PublishReceipt, SealedFile, StagedFile};
use ruviform_media_core::TransportPlan;
use ruviform_media_io::{Error as MediaError, MediaSink, Muxer};
use ruviform_plugin_core::EventKind;
use synvelis_player::EngineConfig;
use synvelis_project::{
    ContentDigest, PLUGIN_STATE_SCHEMA_VERSION, PluginStateEvidence, PluginStateManifest,
    PluginStateQualitySummary, PluginStateReceipt, ProcessorId, StateQualityPolicy,
    is_manifest_name, parse_plugin_state_manifest, plugin_state_manifest_name,
};

use crate::plugin_state::PluginStateProjectionError;

/// Plugin-state quality evidence attached to an offline export
/// recipe (TIM-04, issue #128) — the legacy aggregate-only shape.
///
/// The recipe carries the *observed* capture quality summary from a
/// [`synvelis_project::PluginStateSession`] save/restore plus the
/// manifest digest it came from. Under [`StateQualityPolicy::Strict`]
/// preflight refuses the export when `evidence.exact_eligible()` is
/// false — a `BestEffort`/`Unsupported`/failed plugin state can
/// never silently pass an exact offline requirement. Under
/// `Standard` the evidence is recorded on the receipt verbatim —
/// a conditional save is never reported as perfect reproduction.
///
/// This slice does not instantiate plugins into the render graph;
/// the recipe is quality evidence + gate only.
///
/// The aggregate summary cannot prove per-processor coverage,
/// binding identity or external-dependency exactness. Per-processor
/// evidence travels through [`PluginStateEvidenceRecipe`] on the
/// evidence-aware entry points
/// ([`crate::export::export_with_plugin_state_evidence`]) — the two
/// quality models are mutually exclusive per call.
#[derive(Clone, Debug)]
pub struct PluginStateRecipe {
    /// Save quality policy the evidence was produced under.
    pub policy: StateQualityPolicy,
    /// Aggregate capture-quality evidence.
    pub evidence: PluginStateQualitySummary,
    /// Content digest of the plugin-state manifest the evidence
    /// came from (`None` when evidence was produced without a
    /// published manifest, e.g. a rejected Strict save's summary).
    pub manifest_digest: Option<ContentDigest>,
}

/// Per-processor plugin-state evidence attached to an offline export
/// (TIM-04, issue #128) — the evidence-aware recipe shape.
///
/// The recipe carries the *observed* per-processor capture evidence —
/// the structured [`PluginStateEvidence`] projection of a
/// [`synvelis_project::PluginStateSession`] save — plus the manifest
/// digest it came from. `records` is the single authoritative
/// payload: [`Self::summary`] derives the aggregate
/// [`PluginStateQualitySummary`] from it on every call, so no stored
/// mirror can diverge from the records. Under
/// [`StateQualityPolicy::Strict`] the evidence-aware preflight
/// refuses the export unless every project processor has exactly one
/// exact-eligible evidence record whose binding identity and project
/// revision still match the rendered project — a
/// `BestEffort`/`Unsupported`/failed, missing, duplicated, stale or
/// externally-unpinned record can never silently pass an exact
/// offline requirement. Under `Standard` the evidence is recorded on
/// the receipt verbatim — a conditional save is never reported as
/// perfect reproduction.
///
/// This type is carried beside [`ExportRequest`] on the
/// evidence-aware entry points
/// ([`crate::export::export_with_plugin_state_evidence`],
/// [`crate::export::export_with_host_and_plugin_state_evidence`]) —
/// never through [`ExportRequest::plugin_state`], whose legacy
/// aggregate contract stays frozen. This slice does not instantiate
/// plugins into the render graph; the recipe is quality evidence +
/// gate only.
#[derive(Clone, Debug)]
pub struct PluginStateEvidenceRecipe {
    /// Save quality policy the evidence was produced under.
    pub policy: StateQualityPolicy,
    /// Per-processor structured evidence, one record per captured
    /// processor — the authoritative payload the Strict preflight
    /// gate checks. The aggregate [`PluginStateQualitySummary`] is
    /// derived via [`Self::summary`].
    pub records: Vec<PluginStateEvidence>,
    /// Content digest of the plugin-state manifest the evidence
    /// came from (`None` when evidence was produced without a
    /// published manifest).
    pub manifest_digest: Option<ContentDigest>,
}

impl PluginStateEvidenceRecipe {
    /// Aggregate capture-quality summary implied by `records`.
    #[must_use]
    pub fn summary(&self) -> PluginStateQualitySummary {
        PluginStateQualitySummary::of_evidence(&self.records)
    }

    /// Builds a recipe from a plugin-state save receipt: every record
    /// becomes structured [`PluginStateEvidence`] and the receipt's
    /// manifest digest is carried verbatim.
    #[must_use]
    pub fn from_save_receipt(receipt: &PluginStateReceipt, policy: StateQualityPolicy) -> Self {
        Self {
            policy,
            records: receipt.evidences(),
            manifest_digest: receipt.manifest_digest,
        }
    }

    /// Builds a recipe from a parsed manifest plus its content digest.
    ///
    /// The caller asserts the `manifest`/`manifest_digest` pairing —
    /// this constructor cannot recompute the digest because the
    /// original bytes are already consumed. For evidence admitted from
    /// persisted manifest bytes, prefer
    /// [`Self::from_verified_manifest_bytes`], which binds digest,
    /// bytes and records in one verified step.
    #[must_use]
    pub fn from_manifest(
        manifest: &PluginStateManifest,
        manifest_digest: ContentDigest,
        policy: StateQualityPolicy,
    ) -> Self {
        Self {
            policy,
            records: manifest.evidences(),
            manifest_digest: Some(manifest_digest),
        }
    }

    /// Admits a recipe from verified manifest `bytes` — the Evidence
    /// Admission Boundary for persisted plugin state (TIM-04).
    ///
    /// `records` and `manifest_digest` are produced in one step from
    /// the same bytes: the content digest is computed over `bytes`,
    /// the manifest is parsed and schema-checked, duplicate processor
    /// records are refused, and every entry is projected through
    /// [`PluginStateManifest::evidences`]. When `name` is `Some` it
    /// must be a well-formed content-derived manifest name
    /// (`ps-<digest16>.json`) equal to [`plugin_state_manifest_name`]
    /// of `bytes` — the binding a [`synvelis_project::PluginStateStore`]
    /// read path relies on. Any mismatch fails closed: this
    /// constructor never returns a recipe whose records are not
    /// provably the projection of the verified manifest object.
    ///
    /// Blob bytes are deliberately not read here — blob integrity is
    /// verified at the restore/projection boundary
    /// ([`crate::plugin_state::PersistedPluginStateProjection`],
    /// `synvelis_project::PluginStateSession` restore admission), not
    /// at recipe admission. The recipe carries blob digests as
    /// locators only;
    /// [`crate::preflight::preflight_static_with_plugin_state_evidence`]
    /// remains the consistency gate between these records and the
    /// rendered project.
    ///
    /// # Errors
    /// [`PluginStateProjectionError`] when `bytes` are not a
    /// well-formed current-schema duplicate-free plugin-state
    /// manifest, or `name` is not the content-derived name of `bytes`.
    pub fn from_verified_manifest_bytes(
        bytes: &[u8],
        name: Option<&str>,
        policy: StateQualityPolicy,
    ) -> Result<Self, PluginStateProjectionError> {
        let manifest_digest = ContentDigest::sha256(bytes);
        if let Some(name) = name {
            if !is_manifest_name(name) {
                return Err(PluginStateProjectionError::InvalidManifestName {
                    name: name.to_owned(),
                });
            }
            let computed_name = plugin_state_manifest_name(bytes);
            if computed_name != name {
                return Err(PluginStateProjectionError::ManifestDigestMismatch {
                    name: name.to_owned(),
                    computed_name,
                    digest: manifest_digest,
                });
            }
        }
        let manifest_name = name.map(str::to_owned);
        let manifest = parse_plugin_state_manifest(bytes).map_err(|detail| {
            PluginStateProjectionError::MalformedManifest {
                name: manifest_name.clone(),
                detail,
            }
        })?;
        if manifest.schema_version != PLUGIN_STATE_SCHEMA_VERSION {
            return Err(PluginStateProjectionError::UnsupportedSchema {
                name: manifest_name,
                found: manifest.schema_version,
            });
        }
        let mut seen = BTreeSet::new();
        for entry in &manifest.entries {
            if !seen.insert(entry.processor_id) {
                return Err(PluginStateProjectionError::DuplicateProcessor {
                    processor_id: entry.processor_id,
                });
            }
        }
        Ok(Self {
            policy,
            records: manifest.evidences(),
            manifest_digest: Some(manifest_digest),
        })
    }
}

/// Tail classification handed to the sequential driver.
///
/// `Option<TailPolicy>` on the request, not a variant here: a caller
/// that cannot bound the tail leaves the field `None`, which preflight
/// reports as [`crate::PreflightError::UnknownTail`] — never a silent
/// truncation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailPolicy {
    /// Provably no tail — emit exactly `[start, end)`. Preflight
    /// refuses this when the insert chain provably *carries* a tail
    /// ([`Insert::tail_frames`]), so `None` can never quietly drop
    /// delayed content.
    None,
    /// Provably bounded tail of `frames`.
    Known(u64),
    /// Estimated tail of `frames` — rendered fully, receipt marks the
    /// evidence as estimated.
    Estimated(u64),
}

impl TailPolicy {
    /// Extra emitted frames past `range_end`.
    #[must_use]
    pub const fn frames(self) -> u64 {
        match self {
            Self::None => 0,
            Self::Known(n) | Self::Estimated(n) => n,
        }
    }
}

/// A master-bus insert for the render path. Every variant maps to a
/// deterministic Synvelis processor reporting
/// [`OfflineRenderSupport::Verified`]; nothing here is a plugin.
#[derive(Clone, Debug)]
pub enum Insert {
    /// Constant linear gain (`10^(db/20)`) applied to every channel.
    Gain {
        /// Gain in decibels.
        gain_db: f64,
    },
    /// Stateful one-pole low-pass: `y[n] = a·y[n−1] + x[n]`.
    OnePole {
        /// Pole coefficient.
        a: f32,
        /// Honestly reported processing latency for the PDC pass —
        /// `0` for a plain filter, `> 0` to exercise PDC realignment.
        latency: u32,
    },
    /// Delay-line effect insert: `y[n] = x[n−frames]` (`0` = identity).
    /// The delay *is* the audible content, so the processor reports
    /// `latency() = 0` — it is an effect, not a latency to compensate.
    Delay {
        /// Delay length in frames.
        frames: u32,
    },
}

impl Insert {
    /// Provable bounded tail this insert leaves past `range_end`: a
    /// `Delay` rings its content out for its full length beyond the
    /// range. `OnePole`'s declared latency is PDC-compensated — its
    /// line drains *inside* the emitted range — and its natural IIR
    /// decay is unbounded rather than provably bounded, so it counts
    /// 0 here (callers wanting that decay declare `Known`/`Estimated`,
    /// and `None` truncates it by explicit choice). `Gain` is
    /// memoryless.
    #[must_use]
    pub fn tail_frames(&self) -> u64 {
        match *self {
            Self::Delay { frames } => u64::from(frames),
            _ => 0,
        }
    }
    /// PDC latency this insert's processor declares to the graph —
    /// `OnePole` only; `Delay` is an effect, `Gain` is memoryless.
    #[must_use]
    pub fn declared_latency(&self) -> u64 {
        match *self {
            Self::OnePole { latency, .. } => u64::from(latency),
            _ => 0,
        }
    }
}

/// A staged-sink wrapper for fault injection (bounded-write,
/// failing-flush sinks) — wraps the `&mut StagedFile` borrow the
/// muxer writes through.
pub type WrapSink = Box<dyn for<'a> FnOnce(&'a mut StagedFile) -> Box<dyn MediaSink + 'a> + Send>;
/// A verify hook over the sealed staged file + emitted facts; reads
/// through `SealedFile::open_readback`, never a raw file handle.
pub type DynVerify =
    Box<dyn FnOnce(&mut SealedFile, &OutputFacts) -> Result<(), MediaError> + Send>;
/// A publish step replacing [`SealedFile::publish`].
pub type DynPublish =
    Box<dyn FnOnce(SealedFile, PublishOptions) -> Result<PublishReceipt, PublishFailure> + Send>;
/// A PCM comparison run inside the default verify hook — receives the
/// reopened decoded planes (`planar f32`, one vec per channel);
/// returning `false` fails verification.
pub type PcmExpect = Box<dyn Fn(&[Vec<f32>]) -> bool + Send>;
/// The borrowed form [`crate::verify::reopen_check`] consumes.
pub type PcmExpectRef<'a> = Option<&'a (dyn Fn(&[Vec<f32>]) -> bool + Send + 'a)>;

/// How a caller replaces the output plumbing for fault injection —
/// the same seams [`ruviform_audio::render::RenderOutput`] exposes.
/// The default (all `None`) is the real io-wav path: `open_muxer` over
/// the borrowed `StagedFile`, io-wav encoder, sealed readback verify
/// and [`SealedFile::publish`].
#[derive(Default)]
pub struct OutputHooks {
    /// Wraps the borrowed staged file sink before the muxer is built —
    /// e.g. a bounded-write or failing-flush sink. `None` uses the
    /// `&mut StagedFile` directly.
    pub wrap_sink: Option<WrapSink>,
    /// Replaces the default readback/verify hook entirely. `None` runs
    /// [`crate::verify::reopen_check`] (independent reader: rate,
    /// layout, frame count, plus `expect_pcm` when set).
    pub verify: Option<DynVerify>,
    /// Replaces [`SealedFile::publish`] — e.g. an injected publish
    /// failure. `None` delegates to `SealedFile::publish`.
    pub publish: Option<DynPublish>,
    /// Extra PCM comparison run inside the default verify hook.
    /// Ignored when `verify` is set.
    pub expect_pcm: Option<PcmExpect>,
}

/// One node-scoped offline transport event program.
///
/// `processor` is the stable semantic chain-processor node in the
/// frozen project snapshot. `plan` is the already-compiled ruviform
/// transport plan to install into that node's existing
/// `PluginNodeControl` before rendering starts. The plan is explicit
/// input data rather than a type-erased installer callback; its frame
/// base must match the plugin control's frame base and its positions
/// are transport positions in the exported render clock.
///
/// This representation deliberately does not compile project
/// automation lanes. Compilation of authored automation into a
/// `TransportPlan` is a separate responsibility.
#[derive(Clone, Debug)]
pub struct OfflineTransportEventProgram {
    /// Semantic chain processor that owns the target plugin node.
    pub processor: ProcessorId,
    /// Event payload plan installed before the first render callback.
    pub plan: Arc<TransportPlan<EventKind>>,
}

/// Everything an export needs beyond the frozen snapshot.
///
/// - `range` is half-open `[range_start, range_end)` in sample frames
///   at `engine.sample_rate`.
/// - `tail` must be `Some(..)` — `None` fails preflight as
///   [`crate::PreflightError::UnknownTail`].
/// - `preroll` is the number of transport positions before
///   `range_start` the engine processes as warm-up (stateful DSP is
///   always driven continuously from `range_start - preroll`, clamped
///   to `0` — never chunked or parallelized).
/// - `inserts` install deterministic master-bus DSP in signal order.
/// - `clip_support` is the support level clip renderers report to the
///   ruviform capability gate — `Verified` in production; tests set
///   `Declared`/`Unknown` to exercise the preflight rejection.
#[derive(Debug)]
pub struct ExportRequest {
    /// Headless engine geometry (rate/channels) — `sample_rate` sizes
    /// both the semantic graph and the output; `channels` is the
    /// *output tap* channel count (1 = mono, otherwise stereo). The
    /// semantic graph itself runs at the project's declared routing
    /// port channel count, and a differing output count is bridged
    /// only by the explicit channel map on the device-sink edge —
    /// never an implicit downmix inside the graph. `engine.block_frames`
    /// is unused on the render path: the drive is bounded by
    /// `max_block`.
    pub engine: EngineConfig,
    /// First emitted position (inclusive).
    pub range_start: u64,
    /// Last emitted position (exclusive).
    pub range_end: u64,
    /// Tail classification — `None` is a preflight failure.
    pub tail: Option<TailPolicy>,
    /// Warm-up positions processed before `range_start` (clamped so
    /// the play position never goes below `0`).
    pub preroll: u64,
    /// Destination path — a `StagedFile` temp sibling is written
    /// first and only published on success.
    pub destination: PathBuf,
    /// Publish policy: allow replacing an existing destination.
    pub replace_existing: bool,
    /// Wire sample encoding (must be in `wav_capabilities().sample_formats`).
    pub wire_format: SampleFormat,
    /// Master-bus insert chain in signal order.
    pub inserts: Vec<Insert>,
    /// Physical-call bound for the render (`BlockContract::max_frames`
    /// and the scheduler callback chunk).
    pub max_block: u32,
    /// Offline support level clip renderers report.
    pub clip_support: OfflineRenderSupport,
    /// Plugin-state quality recipe (TIM-04). `None` = the export
    /// makes no plugin-state claim; `Some` under `Strict` is a
    /// fail-closed preflight gate on the evidence's
    /// `exact_eligible()`. Per-processor evidence travels through the
    /// evidence-aware entry points instead — combining this field
    /// with [`PluginStateEvidenceRecipe`] input is a preflight
    /// failure, never a merged claim.
    pub plugin_state: Option<PluginStateRecipe>,
}

/// A custom muxer constructor over the borrowed staged file.
pub(crate) type DynMuxerCtor =
    Box<dyn for<'a> FnOnce(&'a mut StagedFile) -> Result<Box<dyn Muxer + 'a>, MediaError> + Send>;
