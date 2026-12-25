//! Project-authored, fixed MIDI controller mappings.
//!
//! These identities describe a logical controller slot and the intended
//! target. Physical endpoint selection, grants, subscriptions, clocks,
//! Learn candidates and feedback state are runtime responsibilities.

use std::collections::{BTreeMap, BTreeSet};

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error as _, MapAccess, Visitor},
};

use crate::{
    control::{ParameterTarget, quantize_value},
    error::Error,
    id::{ControllerMappingId, ControllerSourceId, ParameterTargetId},
};

/// A logical, project-local controller slot. The label is not an OS port
/// identifier and carries no permission to open an endpoint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerSource {
    /// Stable slot identity.
    pub id: ControllerSourceId,
    /// User-authored display label.
    pub name: String,
}

/// The finite input value contract. Relative encoders, MIDI 2, RPN/NRPN
/// and 14-bit compound controls require separate explicit contracts.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ControllerValueMode {
    /// One canonical MIDI 1.0 absolute seven-bit CC.
    Absolute7,
}

/// A MIDI1 CC address, with group 0 and a non-channel-mode CC.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "ControllerCcAddressRepr", into = "ControllerCcAddressRepr")]
pub struct ControllerCcAddress {
    group: u8,
    channel: u8,
    controller: u8,
    kind: ControllerValueMode,
}

#[derive(Copy, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControllerCcAddressRepr {
    group: u8,
    channel: u8,
    controller: u8,
    kind: ControllerValueMode,
}

impl ControllerCcAddress {
    /// Construct an absolute MIDI1 CC. Channel mode 120..=127 is excluded.
    ///
    /// # Errors
    /// A channel outside 0..=15 or controller outside 0..=119.
    pub fn absolute7(channel: u8, controller: u8) -> Result<Self, Error> {
        if channel >= 16 || controller >= 120 {
            return Err(Error::Validation(
                "controller address outside MIDI1 CC domain".into(),
            ));
        }
        Ok(Self {
            group: 0,
            channel,
            controller,
            kind: ControllerValueMode::Absolute7,
        })
    }

    /// MIDI1 zero-based channel.
    #[must_use]
    pub const fn channel(self) -> u8 {
        self.channel
    }

    /// Absolute seven-bit CC number, excluding channel-mode messages.
    #[must_use]
    pub const fn controller(self) -> u8 {
        self.controller
    }
}

impl TryFrom<ControllerCcAddressRepr> for ControllerCcAddress {
    type Error = Error;
    fn try_from(repr: ControllerCcAddressRepr) -> Result<Self, Error> {
        if repr.group != 0 {
            return Err(Error::Validation(
                "MIDI1 controller mapping requires group 0".into(),
            ));
        }
        match repr.kind {
            ControllerValueMode::Absolute7 => Self::absolute7(repr.channel, repr.controller),
        }
    }
}

impl From<ControllerCcAddress> for ControllerCcAddressRepr {
    fn from(address: ControllerCcAddress) -> Self {
        Self {
            group: address.group,
            channel: address.channel,
            controller: address.controller,
            kind: address.kind,
        }
    }
}

/// Initial takeover policy. A runtime pickup decision must use the
/// current reference and cannot be restored merely by reading this row.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ControllerTakeover {
    /// Wait until the incoming absolute control meets/crosses the value.
    #[default]
    Pickup,
}

/// Normalized endpoints of the CC mapping. Reversed range is legal.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "ControllerRangeRepr", into = "ControllerRangeRepr")]
pub struct ControllerRange {
    min: f64,
    max: f64,
}

#[derive(Copy, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControllerRangeRepr {
    min: f64,
    max: f64,
}

impl ControllerRange {
    /// A finite, nonempty normalized range. Either direction is allowed.
    ///
    /// # Errors
    /// Non-finite, outside `[0, 1]`, or equal endpoints.
    #[allow(clippy::float_cmp)] // equal endpoints are an exact, invalid authored range
    pub fn new(min: f64, max: f64) -> Result<Self, Error> {
        if !min.is_finite()
            || !max.is_finite()
            || !(0.0..=1.0).contains(&min)
            || !(0.0..=1.0).contains(&max)
            || min == max
        {
            return Err(Error::Validation(
                "invalid controller range endpoints".into(),
            ));
        }
        Ok(Self { min, max })
    }

    /// Endpoint for physical value 0.
    #[must_use]
    pub const fn min(self) -> f64 {
        self.min
    }

    /// Endpoint for physical value 127.
    #[must_use]
    pub const fn max(self) -> f64 {
        self.max
    }

    /// Map an actual MIDI1 value, then use the existing target's
    /// quantization contract. Invalid input is not clamped to success.
    ///
    /// # Errors
    /// A value above 127 or an invalid target kind.
    pub fn map_value(self, value: u8, target: &ParameterTarget) -> Result<f64, Error> {
        if value > 127 {
            return Err(Error::Validation(
                "controller value outside seven-bit domain".into(),
            ));
        }
        target.kind.validate()?;
        let mapped = match value {
            0 => self.min,
            127 => self.max,
            value => self.min + (self.max - self.min) * (f64::from(value) / 127.0),
        };
        Ok(quantize_value(target.kind, mapped))
    }
}

impl Default for ControllerRange {
    fn default() -> Self {
        Self { min: 0.0, max: 1.0 }
    }
}

impl TryFrom<ControllerRangeRepr> for ControllerRange {
    type Error = Error;
    fn try_from(repr: ControllerRangeRepr) -> Result<Self, Error> {
        Self::new(repr.min, repr.max)
    }
}

impl From<ControllerRange> for ControllerRangeRepr {
    fn from(range: ControllerRange) -> Self {
        Self {
            min: range.min,
            max: range.max,
        }
    }
}

/// New/edited mapping values. The project writer, not the caller,
/// allocates the stable ID on creation.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerMappingSpec {
    /// Project-local source slot.
    pub source: ControllerSourceId,
    /// Qualified MIDI1 CC address.
    pub cc: ControllerCcAddress,
    /// Stable semantic target, never a raw plugin `ParamId`.
    pub target: ParameterTargetId,
    /// Authored enablement; not an actual endpoint grant.
    pub enabled: bool,
    /// Runtime takeover contract.
    pub takeover: ControllerTakeover,
    /// Normalized authored range.
    pub range: ControllerRange,
    /// Optional distinct feedback address. Runtime output permission is
    /// separate, and live input/feedback collisions are checked there.
    pub feedback_address: Option<ControllerCcAddress>,
}

impl ControllerMappingSpec {
    /// Initial fixed mapping: enabled, pickup, full range, no feedback.
    #[must_use]
    pub fn new(
        source: ControllerSourceId,
        cc: ControllerCcAddress,
        target: ParameterTargetId,
    ) -> Self {
        Self {
            source,
            cc,
            target,
            enabled: true,
            takeover: ControllerTakeover::Pickup,
            range: ControllerRange::default(),
            feedback_address: None,
        }
    }

    fn validate_shape(self) -> Result<(), Error> {
        if self.feedback_address == Some(self.cc) {
            return Err(Error::Validation(
                "feedback address must be distinct from input".into(),
            ));
        }
        Ok(())
    }
}

/// A single authored controller mapping. Its identity survives edits and
/// save/reopen; a removed ID is never reallocated by the project writer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControllerMapping {
    /// Stable mapping identity.
    pub id: ControllerMappingId,
    /// Logical source slot.
    pub source: ControllerSourceId,
    /// Qualified MIDI1 CC address.
    pub cc: ControllerCcAddress,
    /// Semantic target.
    pub target: ParameterTargetId,
    /// Authored enablement, not a permission.
    pub enabled: bool,
    /// Takeover contract.
    pub takeover: ControllerTakeover,
    /// Normalized endpoints.
    pub range: ControllerRange,
    /// Optional, separately authorized feedback address.
    pub feedback_address: Option<ControllerCcAddress>,
}

impl ControllerMapping {
    /// Build a row with the writer-issued identity.
    #[must_use]
    pub const fn from_spec(id: ControllerMappingId, spec: ControllerMappingSpec) -> Self {
        Self {
            id,
            source: spec.source,
            cc: spec.cc,
            target: spec.target,
            enabled: spec.enabled,
            takeover: spec.takeover,
            range: spec.range,
            feedback_address: spec.feedback_address,
        }
    }

    /// Exact values for optimistic replacement and observation.
    #[must_use]
    pub const fn spec(&self) -> ControllerMappingSpec {
        ControllerMappingSpec {
            source: self.source,
            cc: self.cc,
            target: self.target,
            enabled: self.enabled,
            takeover: self.takeover,
            range: self.range,
            feedback_address: self.feedback_address,
        }
    }
}

/// Unlike serde's ordinary map deserializer, repeated stable keys are
/// invalid authored rows, not an implicit last-writer-wins decision.
pub(crate) fn deserialize_controller_rows<'de, D, K, V>(
    deserializer: D,
) -> Result<BTreeMap<K, V>, D::Error>
where
    D: Deserializer<'de>,
    K: Deserialize<'de> + Ord,
    V: Deserialize<'de>,
{
    struct Rows<K, V>(std::marker::PhantomData<(K, V)>);
    impl<'de, K: Deserialize<'de> + Ord, V: Deserialize<'de>> Visitor<'de> for Rows<K, V> {
        type Value = BTreeMap<K, V>;
        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a map with unique controller row identities")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
            let mut rows = BTreeMap::new();
            while let Some((key, value)) = access.next_entry()? {
                if rows.insert(key, value).is_some() {
                    return Err(A::Error::custom("duplicate controller row identity"));
                }
            }
            Ok(rows)
        }
    }
    deserializer.deserialize_map(Rows(std::marker::PhantomData))
}

pub(crate) fn validate_controller_source_name(name: &str) -> Result<(), Error> {
    if name.trim().is_empty() {
        return Err(Error::Validation("controller source label is empty".into()));
    }
    Ok(())
}

fn conflict(source: ControllerSourceId, detail: String) -> Error {
    Error::ControllerMappingConflict {
        source: source.to_tagged(),
        detail,
    }
}

fn validate_references(
    spec: ControllerMappingSpec,
    sources: &BTreeMap<ControllerSourceId, ControllerSource>,
    targets: &BTreeMap<ParameterTargetId, ParameterTarget>,
) -> Result<(), Error> {
    spec.validate_shape()?;
    if !sources.contains_key(&spec.source) {
        return Err(Error::NotFound(format!("controller slot {}", spec.source)));
    }
    if !targets.contains_key(&spec.target) {
        return Err(Error::NotFound(format!("parameter target {}", spec.target)));
    }
    Ok(())
}

/// Validate persisted authored relationships, independent of current
/// endpoint grants. A previously authored mapping can outlive capability
/// drift to read-only; runtime must show Blocked, not delete the row.
pub(crate) fn validate_controller_model(
    sources: &BTreeMap<ControllerSourceId, ControllerSource>,
    mappings: &BTreeMap<ControllerMappingId, ControllerMapping>,
    targets: &BTreeMap<ParameterTargetId, ParameterTarget>,
) -> Result<(), Error> {
    for (key, source) in sources {
        if *key != source.id || !crate::routing::is_issuable_raw(key.raw()) {
            return Err(Error::Validation(
                "controller source identity invalid or differs from map key".into(),
            ));
        }
        validate_controller_source_name(&source.name)?;
    }
    let mut addresses = BTreeSet::new();
    for (key, mapping) in mappings {
        if *key != mapping.id || !crate::routing::is_issuable_raw(key.raw()) {
            return Err(Error::Validation(
                "controller mapping identity invalid or differs from map key".into(),
            ));
        }
        validate_references(mapping.spec(), sources, targets)?;
        if !addresses.insert((mapping.source, mapping.cc)) {
            return Err(conflict(
                mapping.source,
                "duplicate authored controller address".into(),
            ));
        }
    }
    Ok(())
}

/// Admission of a new or explicitly replaced authored mapping. Existing
/// read-only rows survive drift but cannot gain/redirect write authority.
pub(crate) fn validate_controller_write(
    spec: ControllerMappingSpec,
    sources: &BTreeMap<ControllerSourceId, ControllerSource>,
    mappings: &BTreeMap<ControllerMappingId, ControllerMapping>,
    targets: &BTreeMap<ParameterTargetId, ParameterTarget>,
    replacing: Option<ControllerMappingId>,
) -> Result<(), Error> {
    validate_references(spec, sources, targets)?;
    let disables_same_row = replacing
        .and_then(|id| mappings.get(&id))
        .is_some_and(|row| {
            let mut prior = row.spec();
            prior.enabled = false;
            !spec.enabled && prior == spec
        });
    if targets[&spec.target].is_readonly() && !disables_same_row {
        return Err(Error::WriteRejected {
            means: "controller-mapping".into(),
            rejection: "target is read-only".into(),
        });
    }
    if let Some(row) = mappings
        .values()
        .find(|row| Some(row.id) != replacing && row.source == spec.source && row.cc == spec.cc)
    {
        return Err(conflict(
            spec.source,
            format!("address already mapped by {}", row.id),
        ));
    }
    Ok(())
}

/// Exact compare-and-replace guard; a previously observed row may not
/// be silently changed/removed on behalf of a stale editor.
pub(crate) fn validate_controller_replace(
    actual: &ControllerMapping,
    expected: &ControllerMapping,
) -> Result<(), Error> {
    if actual != expected {
        return Err(conflict(
            actual.source,
            format!("controller mapping {} changed", actual.id),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{ControlModel, MASTER_FADER_RAW};
    use crate::id::StripId;

    #[test]
    fn midi_address_range_and_feedback_shape_are_closed() {
        let cc = ControllerCcAddress::absolute7(15, 119).unwrap();
        assert_eq!((cc.channel(), cc.controller()), (15, 119));
        assert!(ControllerCcAddress::absolute7(16, 74).is_err());
        assert!(ControllerCcAddress::absolute7(0, 120).is_err());
        let mut serialized = serde_json::to_value(cc).unwrap();
        serialized["group"] = serde_json::json!(1);
        assert!(serde_json::from_value::<ControllerCcAddress>(serialized).is_err());
        for (min, max) in [
            (f64::NAN, 1.0),
            (0.0, f64::INFINITY),
            (-0.1, 1.0),
            (0.5, 0.5),
            (0.0, 1.1),
        ] {
            assert!(ControllerRange::new(min, max).is_err());
        }
        let control = ControlModel::bootstrap(StripId::new(1));
        let target = &control.targets[&ParameterTargetId::new(MASTER_FADER_RAW)];
        let range = ControllerRange::new(1.0, 0.0).unwrap();
        assert_eq!(
            range.map_value(0, target).unwrap().to_bits(),
            1.0f64.to_bits()
        );
        assert_eq!(
            range.map_value(127, target).unwrap().to_bits(),
            0.0f64.to_bits()
        );
        assert!(range.map_value(128, target).is_err());
        let mut spec = ControllerMappingSpec::new(ControllerSourceId::new(7), cc, target.id);
        spec.feedback_address = Some(cc);
        assert!(spec.validate_shape().is_err());
        spec.feedback_address = Some(ControllerCcAddress::absolute7(15, 118).unwrap());
        assert!(spec.validate_shape().is_ok());
    }

    #[test]
    fn authored_address_is_unique_per_slot_without_runtime_grant() {
        let control = ControlModel::bootstrap(StripId::new(1));
        let target = ParameterTargetId::new(MASTER_FADER_RAW);
        let a = ControllerSourceId::new(7);
        let b = ControllerSourceId::new(8);
        let sources = BTreeMap::from([
            (
                a,
                ControllerSource {
                    id: a,
                    name: "slot A".into(),
                },
            ),
            (
                b,
                ControllerSource {
                    id: b,
                    name: "slot B".into(),
                },
            ),
        ]);
        let cc = ControllerCcAddress::absolute7(0, 74).unwrap();
        let first = ControllerMapping::from_spec(
            ControllerMappingId::new(9),
            ControllerMappingSpec::new(a, cc, target),
        );
        let second = ControllerMapping::from_spec(
            ControllerMappingId::new(10),
            ControllerMappingSpec::new(b, cc, target),
        );
        let mut mappings = BTreeMap::from([(first.id, first.clone()), (second.id, second.clone())]);
        validate_controller_model(&sources, &mappings, &control.targets).unwrap();
        let duplicate = ControllerMappingSpec::new(a, cc, target);
        assert!(matches!(
            validate_controller_write(duplicate, &sources, &mappings, &control.targets, None),
            Err(Error::ControllerMappingConflict { .. })
        ));
        validate_controller_write(
            duplicate,
            &sources,
            &mappings,
            &control.targets,
            Some(first.id),
        )
        .unwrap();
        assert!(validate_controller_replace(&second, &first).is_err());
        let mut third = ControllerMapping::from_spec(ControllerMappingId::new(11), duplicate);
        third.enabled = false;
        mappings.insert(third.id, third);
        assert!(matches!(
            validate_controller_model(&sources, &mappings, &control.targets),
            Err(Error::ControllerMappingConflict { .. })
        ));
    }
}
