//! Source-only proof for either separately qualified picture fork. The
//! existing ordinary/native-only copy contract is unchanged.

use super::super::Plan;
use super::{
    BTreeMap, Failure, FileProof, FileStamp, Inventory, Result, RootedDir, check_proof, file_proof,
    interrupted, inventory, stamp,
};

/// All verified source snapshot/metadata bytes and the complete union
/// of required Saved and captured Live media. These proofs authorize
/// neither copying old history nor adopting the source's ownership.
pub(super) struct PictureSourceProof {
    entries: Inventory,
    proofs: BTreeMap<String, FileProof>,
    stamps: BTreeMap<String, FileStamp>,
}

fn changed(error: Failure) -> Failure {
    if error.reason == "cancelled" {
        error
    } else {
        Failure::new("source-basis-changed")
    }
}

fn observe(
    root: &RootedDir,
    name: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<(FileProof, FileStamp)> {
    interrupted(cancelled)?;
    let before = stamp(root, name).map_err(changed)?;
    let proof = file_proof(root, name, cancelled, None).map_err(changed)?;
    let after = stamp(root, name).map_err(changed)?;
    if before != after || after.bytes != proof.bytes {
        return Err(Failure::new("source-basis-changed"));
    }
    Ok((proof, after))
}

impl PictureSourceProof {
    pub(super) fn capture(
        root: &RootedDir,
        plan: &Plan,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let mut result = Self {
            entries: plan.entries.clone(),
            proofs: BTreeMap::new(),
            stamps: BTreeMap::new(),
        };
        result.check_inventory(root, cancelled)?;
        for name in plan.metadata.keys().chain(plan.required_media.iter()) {
            let (proof, stamp) = observe(root, name, cancelled)?;
            check_proof(plan, name, &proof)?;
            result.proofs.insert(name.clone(), proof);
            result.stamps.insert(name.clone(), stamp);
        }
        result.check_inventory(root, cancelled)?;
        Ok(result)
    }

    fn check_inventory(&self, root: &RootedDir, cancelled: &dyn Fn() -> bool) -> Result<()> {
        if inventory(root, true, cancelled).map_err(changed)? != self.entries {
            return Err(Failure::new("source-basis-changed"));
        }
        Ok(())
    }

    /// Streaming recheck on the worker, while the existing cooperating
    /// source lease is held. Historic-only roots are not omitted because
    /// they are absent from the destination.
    pub(super) fn verify(&mut self, root: &RootedDir, cancelled: &dyn Fn() -> bool) -> Result<()> {
        self.check_inventory(root, cancelled)?;
        let mut stamps = BTreeMap::new();
        for (name, expected) in &self.proofs {
            let (proof, stamp) = observe(root, name, cancelled)?;
            if proof != *expected {
                return Err(Failure::new("source-basis-changed"));
            }
            stamps.insert(name.clone(), stamp);
        }
        self.check_inventory(root, cancelled)?;
        self.stamps = stamps;
        Ok(())
    }

    /// Small final owner-thread fence following the streaming worker
    /// recheck. Like the ordinary destination fence, this detects normal
    /// late modifications without rehashing media on the owner thread;
    /// it does not claim control of arbitrary external writers.
    pub(super) fn check_stamps(&self, root: &RootedDir) -> Result<()> {
        self.check_inventory(root, &|| false)?;
        if self.stamps.len() != self.proofs.len() {
            return Err(Failure::new("source-basis-changed"));
        }
        for (name, expected) in &self.stamps {
            if stamp(root, name).map_err(changed)? != *expected {
                return Err(Failure::new("source-basis-changed"));
            }
        }
        Ok(())
    }
}
