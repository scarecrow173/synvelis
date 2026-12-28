//! Worker byte proofs and the final owner-thread check for both directories.

use super::super::{
    BTreeMap, Failure, FileProof, FollowMode, Inventory, NodeKind, PathBuf, Plan,
    RECORDING_RETIREMENTS_SIDECAR, Result, RootedDir, check_proof, file_proof, interrupted,
    inventory, relative, rooted, same_directory,
};
use super::check_bound_roots;
use ruviform_io_file::rooted::NodeId;
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    identity: NodeId,
    bytes: u64,
    modified: SystemTime,
}

fn stamp(root: &RootedDir, name: &str) -> Result<FileStamp> {
    let info = root
        .metadata(&relative(name)?, FollowMode::NoFollow)
        .map_err(|_| Failure::new("destination-changed"))?;
    if info.kind != NodeKind::File {
        return Err(Failure::new("destination-changed"));
    }
    Ok(FileStamp {
        identity: info.identity,
        bytes: info.byte_len.ok_or(Failure::new("unknown-file-size"))?,
        modified: info
            .modified
            .ok_or(Failure::new("destination-stamp-unavailable"))?,
    })
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Side {
    Source,
    Destination,
}

pub(super) struct BundleProof {
    pub(super) root: RootedDir,
    pub(super) path: PathBuf,
    pub(super) entries: Inventory,
    pub(super) files: BTreeMap<String, FileProof>,
    stamps: BTreeMap<String, FileStamp>,
    side: Side,
}

impl BundleProof {
    pub(super) fn capture(
        root: RootedDir,
        path: PathBuf,
        plan: &Plan,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let mut source = Self {
            root,
            path,
            side: Side::Source,
            entries: plan.entries.clone(),
            files: BTreeMap::new(),
            stamps: BTreeMap::new(),
        };
        source.check_inventory(cancelled)?;
        for name in plan.metadata.keys().chain(plan.content.keys()) {
            let (proof, stamp) = source.observe(name, cancelled)?;
            check_proof(plan, name, &proof)?;
            source.files.insert(name.clone(), proof);
            source.stamps.insert(name.clone(), stamp);
        }
        source.check_inventory(cancelled)?;
        Ok(source)
    }

    pub(super) fn destination(path: PathBuf) -> Result<Self> {
        Ok(Self {
            root: rooted(&path)?,
            path,
            side: Side::Destination,
            entries: Inventory::new(),
            files: BTreeMap::new(),
            stamps: BTreeMap::new(),
        })
    }

    pub(super) fn expect(&mut self, name: String, proof: FileProof) {
        self.entries.insert(name.clone(), NodeKind::File);
        self.files.insert(name, proof);
    }

    fn changed(&self, reason: &'static str) -> Failure {
        Failure::new(match self.side {
            Side::Source => "source-basis-changed",
            Side::Destination => reason,
        })
    }

    fn read_error(&self, failure: Failure) -> Failure {
        if failure.reason == "cancelled" {
            failure
        } else {
            self.changed("destination-content-changed")
        }
    }

    fn check_inventory(&self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        interrupted(cancelled)?;
        if !same_directory(&self.root, &self.path)? {
            return Err(self.changed("destination-changed"));
        }
        check_bound_roots(&self.root, &self.entries)?;
        let actual = inventory(&self.root, self.side == Side::Source, cancelled)
            .map_err(|error| self.read_error(error))?;
        if actual != self.entries {
            return Err(self.changed("destination-changed"));
        }
        Ok(())
    }

    fn observe(&self, name: &str, cancelled: &dyn Fn() -> bool) -> Result<(FileProof, FileStamp)> {
        interrupted(cancelled)?;
        let before = stamp(&self.root, name).map_err(|e| self.read_error(e))?;
        let proof =
            file_proof(&self.root, name, cancelled, None).map_err(|e| self.read_error(e))?;
        let after = stamp(&self.root, name).map_err(|e| self.read_error(e))?;
        if before != after || after.bytes != proof.bytes {
            return Err(self.changed("destination-content-changed"));
        }
        Ok((proof, after))
    }

    pub(super) fn verify(&mut self, cancelled: &dyn Fn() -> bool) -> Result<()> {
        self.check_inventory(cancelled)?;
        let mut stamps = BTreeMap::new();
        for (name, expected) in &self.files {
            let (proof, stamp) = self.observe(name, cancelled)?;
            if proof != *expected {
                return Err(self.changed("destination-content-changed"));
            }
            stamps.insert(name.clone(), stamp);
        }
        self.check_inventory(cancelled)?;
        self.stamps = stamps;
        Ok(())
    }

    /// Media were hashed on the worker. Check for normal late replacements
    /// here and reread the mutable authority pointers even if timestamps match.
    pub(super) fn check_stamps(&self) -> Result<()> {
        self.check_inventory(&|| false)?;
        if self.stamps.len() != self.files.len() {
            return Err(self.changed("destination-changed"));
        }
        for (name, expected) in &self.stamps {
            if stamp(&self.root, name).map_err(|error| self.read_error(error))? != *expected {
                return Err(self.changed("destination-content-changed"));
            }
            if matches!(
                name.as_str(),
                "HEAD" | "plugin-state/HEAD" | RECORDING_RETIREMENTS_SIDECAR
            ) || (self.side == Side::Destination && name.starts_with("snapshots/"))
            {
                let proof = file_proof(&self.root, name, &|| false, None)
                    .map_err(|e| self.read_error(e))?;
                if self.files.get(name) != Some(&proof) {
                    return Err(self.changed("destination-content-changed"));
                }
            }
        }
        Ok(())
    }
}
