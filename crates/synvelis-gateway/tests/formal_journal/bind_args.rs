//! Issue #659 slice 45 — args schema semantics explicit-state oracles.
//!
//! Slice 43/44 pinned `WireRequest::parse`; this slice pins the `args`
//! contract that remained open: how `ValueSchema::validate` interprets
//! an argument value, and how `Gateway::bind` composes schema
//! resolution, compatibility, and validation into the typed pipeline.
//!
//! Two deterministic finite oracles:
//!
//! 1. `args_schema_validate_explicit_state_oracle` — one atomic action
//!    is one `ValueSchema::validate("args", &value)` call over an
//!    explicit `(schema, value)` pair. Expectations are exact
//!    `Result<(), GatewayError>` values: `SchemaViolation` path and
//!    reason strings are contractual (they are the disclosed
//!    `safe_message` payload), and the typed errors
//!    (`WrongTimeDomain`, `WrongResourceKind`, `InvalidId`) are
//!    compared field-for-field. Every `ValueSchema` variant is
//!    exercised on both accept and reject sides, including the
//!    semantics that are easy to get wrong: `FieldSchema::optional`
//!    excuses *absence* but not `null` (only `ValueSchema::Optional`
//!    accepts `null`), `Array` length bounds precede element checks,
//!    `Object` checks declared fields before unknown keys, unknown-key
//!    scans iterate in sorted key order, `TimeRange` ignores unknown
//!    members and never bounds `start`, `String` length counts chars
//!    not bytes, and `Integer` uses `as_i64` (no float/u64 coercion).
//!
//! 2. `bind_args_schema_explicit_state_oracle` — one atomic action is
//!    `Gateway::parse_wire` + `Gateway::bind` over one immutable wire
//!    `serde_json::Value`. Expectations are `Ok(OperationRequest)`
//!    (with args/input-schema/caller/ref echo assertions) or an exact
//!    `GatewayError` code. Pipeline ordering is pinned: capability
//!    resolution, availability, schema resolution, schema
//!    compatibility, project id, target, and consistency all precede
//!    args validation, which precedes task/grant/idempotency ref
//!    construction. The requested schema version — not the declared
//!    one — selects the `ValueSchema` that validates args, and the
//!    *requested* `SchemaRef` is what `input_schema()` reports.
//!
//! Boundary (see `evidence/sv659/slice45-args-schema-explicit-state-boundary.md`):
//! finite schema shapes only — every `ValueSchema` variant with
//! representative bounds — composition to bounded depth, the fixture
//! capabilities plus test-local registrations covering variants the
//! fixtures lack. Excluded: arbitrary-depth/arbitrary-shape args
//! schemas (unbounded product input), registry/capability internals
//! beyond bind's public seam, invoke/authorization/executor behavior,
//! serde internals, raw JSON bytes, duplicate keys, allocation
//! failure, and any whole-product guarantee.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use synvelis_gateway::fixture::{self, FixtureAdapter};
use synvelis_gateway::request::{
    CallerIdentity, Consistency, ConsistencyKind, OperationRequest, Principal, PrincipalKind,
    ResourceKind, TimeDomain,
};
use synvelis_gateway::schema::{FieldSchema, SchemaRef, SchemaVersion, ValueSchema};
use synvelis_gateway::{
    Availability, CapabilityDescriptor, CapabilityId, CapabilityRef, CapabilityVersion,
    DataAccessSet, EffectSet, ErrorEnvelope, ExecutionContract, Gateway, GatewayError, GrantRef,
    IdempotencyKey, OperationDomain, OperationTarget, PermissionSet, TargetContract, TaskRef,
};
use synvelis_project::{ClipId, ProjectId, SourceId};

const PROJECT_RAW: u128 = 42;
const SOURCE_RAW: u128 = 10;
const CLIP_RAW: u128 = 11;
const PRINCIPAL_TEXT: &str = "sv659-slice45-agent";

fn project_tagged() -> String {
    ProjectId::new(PROJECT_RAW).to_tagged()
}

fn source_tagged() -> String {
    SourceId::new(SOURCE_RAW).to_tagged()
}

fn agent_principal() -> Principal {
    Principal::new(PrincipalKind::Agent, PRINCIPAL_TEXT).expect("literal principal")
}

fn agent_caller() -> CallerIdentity {
    FixtureAdapter::for_testing()
        .agent(PRINCIPAL_TEXT)
        .expect("literal principal")
}

fn fixture_gateway() -> Gateway {
    let mut gw = Gateway::new();
    fixture::install(&mut gw).expect("fixture install");
    gw
}

fn viol(path: &str, reason: &str) -> GatewayError {
    GatewayError::SchemaViolation {
        path: path.to_owned(),
        reason: reason.to_owned(),
    }
}

fn wrong_domain(expected: TimeDomain, actual: TimeDomain) -> GatewayError {
    GatewayError::WrongTimeDomain { expected, actual }
}

fn wrong_kind(expected: ResourceKind, actual: ResourceKind) -> GatewayError {
    GatewayError::WrongResourceKind { expected, actual }
}

fn invalid_id(text: &str) -> GatewayError {
    GatewayError::InvalidId {
        text: text.to_owned(),
    }
}

// ── oracle 1: ValueSchema::validate explicit-state contract ──
//
// One atomic action is one `schema.validate("args", &value)` call.
// The expected value is the complete `Result<(), GatewayError>` —
// path and reason strings are contractual disclosure text, and the
// typed variants are compared field-for-field.

/// `ValueSchema` variant tags that must each reach both accept and
/// reject — the enum declares exactly these 10 variants.
const VALIDATE_VARIANTS: &[&str] = &[
    "array",
    "bool",
    "enum",
    "id",
    "integer",
    "number",
    "object",
    "optional",
    "string",
    "time-range",
];

/// Row tag for bounded-composition schemas (object-in-object,
/// array-of-object, deep nesting, optional-wrapped object,
/// multi-violation ordering). Composition is a coverage category,
/// not a `ValueSchema` variant, so it is counted separately from
/// [`VALIDATE_VARIANTS`].
const COMPOSE_TAG: &str = "compose";

#[derive(Default)]
struct ValidateOracle {
    rows: usize,
    accepts: usize,
    violations: usize,
    typed_errors: usize,
    variants: BTreeSet<&'static str>,
    variant_accepts: BTreeMap<&'static str, usize>,
    variant_rejects: BTreeMap<&'static str, usize>,
    composition_rows: usize,
}

impl ValidateOracle {
    #[allow(clippy::needless_pass_by_value)] // each row constructs its expected Result inline
    fn check(
        &mut self,
        schema: &ValueSchema,
        value: &Value,
        expected: Result<(), GatewayError>,
        ctx: &str,
        variant: &'static str,
    ) {
        self.rows += 1;
        // Composition rows span several variants; they are a coverage
        // category, not a `ValueSchema` variant, so they feed
        // `composition_rows` instead of the variant reachability sets.
        let variant_key = if variant == COMPOSE_TAG {
            self.composition_rows += 1;
            None
        } else {
            self.variants.insert(variant);
            Some(variant)
        };
        let actual = schema.validate("args", value);
        match &actual {
            Ok(()) => {
                self.accepts += 1;
                if let Some(key) = variant_key {
                    *self.variant_accepts.entry(key).or_default() += 1;
                }
            }
            Err(GatewayError::SchemaViolation { .. }) => {
                self.violations += 1;
                if let Some(key) = variant_key {
                    *self.variant_rejects.entry(key).or_default() += 1;
                }
            }
            Err(
                GatewayError::WrongTimeDomain { .. }
                | GatewayError::WrongResourceKind { .. }
                | GatewayError::InvalidId { .. },
            ) => {
                self.typed_errors += 1;
                if let Some(key) = variant_key {
                    *self.variant_rejects.entry(key).or_default() += 1;
                }
            }
            Err(other) => panic!("validate closed-set violation at {ctx}: {other:?}"),
        }
        assert_eq!(
            actual, expected,
            "validate oracle mismatch at {ctx}: input {value}"
        );
    }
}

/// Deterministic finite explicit-state oracle for `ValueSchema::validate`
/// — the args-schema semantics half of the slice-45 boundary.
///
/// The finite state is every `ValueSchema` variant with representative
/// bounds plus bounded composition (object-in-object, array-of-object,
/// optional-wrapped object, three-level nesting, and multi-violation
/// ordering). Excluded: unbounded schema shapes, the bind pipeline
/// (oracle 2 owns it), and product-wide guarantees.
#[allow(clippy::too_many_lines)] // exhaustive finite table stays in one oracle for auditability
#[test]
fn args_schema_validate_explicit_state_oracle() {
    let mut oracle = ValidateOracle::default();

    // ── Bool ──
    let boolean = ValueSchema::Bool;
    for (value, expected) in [
        (json!(true), Ok(())),
        (json!(false), Ok(())),
        (json!(0), Err(viol("args", "expected a boolean"))),
        (json!(1), Err(viol("args", "expected a boolean"))),
        (json!(1.5), Err(viol("args", "expected a boolean"))),
        (json!("true"), Err(viol("args", "expected a boolean"))),
        (Value::Null, Err(viol("args", "expected a boolean"))),
        (json!([]), Err(viol("args", "expected a boolean"))),
        (json!({}), Err(viol("args", "expected a boolean"))),
    ] {
        oracle.check(&boolean, &value, expected, "bool", "bool");
    }

    // ── Integer, bounded ──
    let bounded = ValueSchema::Integer {
        min: Some(0),
        max: Some(127),
    };
    for (value, expected) in [
        (json!(-1), Err(viol("args", "below minimum 0"))),
        (json!(0), Ok(())),
        (json!(1), Ok(())),
        (json!(126), Ok(())),
        (json!(127), Ok(())),
        (json!(128), Err(viol("args", "above maximum 127"))),
        (json!(i64::MIN), Err(viol("args", "below minimum 0"))),
        (json!(i64::MAX), Err(viol("args", "above maximum 127"))),
        (json!(1.5), Err(viol("args", "expected an integer"))),
        (json!(1.0), Err(viol("args", "expected an integer"))),
        (json!("64"), Err(viol("args", "expected an integer"))),
        (json!(true), Err(viol("args", "expected an integer"))),
        (Value::Null, Err(viol("args", "expected an integer"))),
        (json!([]), Err(viol("args", "expected an integer"))),
        (json!({}), Err(viol("args", "expected an integer"))),
        (json!(u64::MAX), Err(viol("args", "expected an integer"))),
    ] {
        oracle.check(&bounded, &value, expected, "integer-bounded", "integer");
    }

    // Integer, unbounded — open bounds accept the i64 extremes.
    let unbounded = ValueSchema::Integer {
        min: None,
        max: None,
    };
    for (value, expected) in [
        (json!(i64::MIN), Ok(())),
        (json!(i64::MAX), Ok(())),
        (json!(-42), Ok(())),
        (json!(0), Ok(())),
        (json!(999_999), Ok(())),
    ] {
        oracle.check(&unbounded, &value, expected, "integer-unbounded", "integer");
    }

    // Integer, min-only.
    let min_only = ValueSchema::Integer {
        min: Some(5),
        max: None,
    };
    for (value, expected) in [
        (json!(4), Err(viol("args", "below minimum 5"))),
        (json!(5), Ok(())),
        (json!(i64::MAX), Ok(())),
    ] {
        oracle.check(&min_only, &value, expected, "integer-min-only", "integer");
    }

    // ── Number ──
    let number = ValueSchema::Number;
    for (value, expected) in [
        (json!(0), Ok(())),
        (json!(-7), Ok(())),
        (json!(1.5), Ok(())),
        (json!(-0.25), Ok(())),
        (json!(1e300), Ok(())),
        (json!(u64::MAX), Ok(())),
        (json!(i64::MIN), Ok(())),
        (json!("1.5"), Err(viol("args", "expected a number"))),
        (json!(true), Err(viol("args", "expected a number"))),
        (Value::Null, Err(viol("args", "expected a number"))),
        (json!([]), Err(viol("args", "expected a number"))),
        (json!({}), Err(viol("args", "expected a number"))),
    ] {
        oracle.check(&number, &value, expected, "number", "number");
    }

    // ── String, bounded — length counts chars, not bytes ──
    let bounded_str = ValueSchema::String { max_len: Some(4) };
    for (value, expected) in [
        (json!(""), Ok(())),
        (json!("a"), Ok(())),
        (json!("abcd"), Ok(())),
        (json!("abcde"), Err(viol("args", "longer than 4 chars"))),
        (json!("日本語"), Ok(())),
        (json!("日本語あ"), Ok(())),
        (
            json!("日本語あい"),
            Err(viol("args", "longer than 4 chars")),
        ),
        (json!(42), Err(viol("args", "expected a string"))),
        (Value::Null, Err(viol("args", "expected a string"))),
        (json!(true), Err(viol("args", "expected a string"))),
        (json!([]), Err(viol("args", "expected a string"))),
        (json!({}), Err(viol("args", "expected a string"))),
    ] {
        oracle.check(&bounded_str, &value, expected, "string-bounded", "string");
    }

    // String, unbounded.
    let unbounded_str = ValueSchema::String { max_len: None };
    for (value, expected) in [
        (json!(""), Ok(())),
        (json!("x".repeat(1000)), Ok(())),
        (json!("日本語テスト"), Ok(())),
    ] {
        oracle.check(
            &unbounded_str,
            &value,
            expected,
            "string-unbounded",
            "string",
        );
    }

    // ── Id — tagged stable ids of exactly one kind ──
    let source_id = ValueSchema::Id {
        kind: ResourceKind::Source,
    };
    let bogus_32 = format!("bogus-{}", "0".repeat(32));
    let source_31 = format!("source-{}", "a".repeat(31));
    let source_33 = format!("source-{}", "a".repeat(33));
    let source_nonhex = format!("source-{}", "g".repeat(32));
    for (value, expected) in [
        (json!(SourceId::new(3).to_tagged()), Ok(())),
        (json!(SourceId::new(u128::MAX).to_tagged()), Ok(())),
        (
            json!(ClipId::new(CLIP_RAW).to_tagged()),
            Err(wrong_kind(ResourceKind::Source, ResourceKind::Clip)),
        ),
        (
            json!(ProjectId::new(PROJECT_RAW).to_tagged()),
            Err(wrong_kind(ResourceKind::Source, ResourceKind::Project)),
        ),
        (json!("nonsense"), Err(invalid_id("nonsense"))),
        (json!(""), Err(invalid_id(""))),
        (json!("source-"), Err(invalid_id("source-"))),
        (json!(source_31), Err(invalid_id(&source_31))),
        (json!(source_33), Err(invalid_id(&source_33))),
        (json!(bogus_32.clone()), Err(invalid_id(&bogus_32))),
        (
            json!(source_nonhex.clone()),
            Err(invalid_id(&source_nonhex)),
        ),
        (json!(42), Err(viol("args", "expected a tagged id string"))),
        (
            Value::Null,
            Err(viol("args", "expected a tagged id string")),
        ),
        (json!([]), Err(viol("args", "expected a tagged id string"))),
    ] {
        oracle.check(&source_id, &value, expected, "id-source", "id");
    }
    // The expected kind is schema data, not a constant: a second kind
    // instance must flip both accept and WrongResourceKind sides.
    let project_id = ValueSchema::Id {
        kind: ResourceKind::Project,
    };
    oracle.check(
        &project_id,
        &json!(ProjectId::new(PROJECT_RAW).to_tagged()),
        Ok(()),
        "id-project-accept",
        "id",
    );
    oracle.check(
        &project_id,
        &json!(SourceId::new(SOURCE_RAW).to_tagged()),
        Err(wrong_kind(ResourceKind::Project, ResourceKind::Source)),
        "id-project-wrong-kind",
        "id",
    );
    let clip_id = ValueSchema::Id {
        kind: ResourceKind::Clip,
    };
    oracle.check(
        &clip_id,
        &json!(ClipId::new(CLIP_RAW).to_tagged()),
        Ok(()),
        "id-clip-accept",
        "id",
    );

    // ── Enum ──
    let play_enum = ValueSchema::Enum {
        values: vec!["play".to_owned(), "stop".to_owned(), "locate".to_owned()],
    };
    for (value, expected) in [
        (json!("play"), Ok(())),
        (json!("stop"), Ok(())),
        (json!("locate"), Ok(())),
        (
            json!("pause"),
            Err(viol("args", "expected one of play, stop, locate")),
        ),
        (
            json!("Play"),
            Err(viol("args", "expected one of play, stop, locate")),
        ),
        (
            json!(""),
            Err(viol("args", "expected one of play, stop, locate")),
        ),
        (
            json!(" play"),
            Err(viol("args", "expected one of play, stop, locate")),
        ),
        (json!(42), Err(viol("args", "expected an enum string"))),
        (Value::Null, Err(viol("args", "expected an enum string"))),
        (json!([]), Err(viol("args", "expected an enum string"))),
    ] {
        oracle.check(&play_enum, &value, expected, "enum", "enum");
    }
    // An empty value set rejects every string — the joined reason is
    // the literal "expected one of " (trailing space is contractual).
    let empty_enum = ValueSchema::Enum { values: vec![] };
    oracle.check(
        &empty_enum,
        &json!("anything"),
        Err(viol("args", "expected one of ")),
        "enum-empty",
        "enum",
    );
    oracle.check(
        &empty_enum,
        &json!(42),
        Err(viol("args", "expected an enum string")),
        "enum-empty-nonstring",
        "enum",
    );

    // ── Array — length bound precedes element checks ──
    let bounded_arr = ValueSchema::Array {
        item: Box::new(ValueSchema::Integer {
            min: None,
            max: None,
        }),
        max_len: Some(3),
    };
    for (value, expected) in [
        (json!([]), Ok(())),
        (json!([1]), Ok(())),
        (json!([1, 2, 3]), Ok(())),
        (
            json!([1, 2, 3, 4]),
            Err(viol("args", "more than 3 elements")),
        ),
        (
            json!([1, 2, 3, 4, "x"]),
            Err(viol("args", "more than 3 elements")),
        ),
        (
            json!([1, "x", 3]),
            Err(viol("args[1]", "expected an integer")),
        ),
        (json!(["x", 1]), Err(viol("args[0]", "expected an integer"))),
        (
            json!([1, 2, "x"]),
            Err(viol("args[2]", "expected an integer")),
        ),
        (json!(42), Err(viol("args", "expected an array"))),
        (Value::Null, Err(viol("args", "expected an array"))),
        (json!("x"), Err(viol("args", "expected an array"))),
        (json!({}), Err(viol("args", "expected an array"))),
    ] {
        oracle.check(&bounded_arr, &value, expected, "array-bounded", "array");
    }

    let bool_arr = ValueSchema::Array {
        item: Box::new(ValueSchema::Bool),
        max_len: None,
    };
    for (value, expected) in [
        (json!([]), Ok(())),
        (json!([true, false]), Ok(())),
        (json!(vec![true; 100]), Ok(())),
        (
            json!([true, "x"]),
            Err(viol("args[1]", "expected a boolean")),
        ),
        (json!(42), Err(viol("args", "expected an array"))),
    ] {
        oracle.check(&bool_arr, &value, expected, "array-unbounded", "array");
    }

    // Array of objects — element paths compose `args[i].field`.
    let obj_arr = ValueSchema::Array {
        item: Box::new(ValueSchema::Object {
            fields: BTreeMap::from([(
                "n".to_owned(),
                FieldSchema::required(ValueSchema::Integer {
                    min: Some(1),
                    max: None,
                }),
            )]),
            deny_unknown: true,
        }),
        max_len: None,
    };
    for (value, expected) in [
        (json!([]), Ok(())),
        (json!([{"n": 1}, {"n": 2}]), Ok(())),
        (
            json!([{"n": 1}, {"n": 0}]),
            Err(viol("args[1].n", "below minimum 1")),
        ),
        (
            json!([{"n": 1, "zz": 9}]),
            Err(viol("args[0].zz", "unknown field")),
        ),
        (
            json!([{"n": "x"}]),
            Err(viol("args[0].n", "expected an integer")),
        ),
        (
            json!([{}]),
            Err(viol("args[0].n", "missing required field")),
        ),
    ] {
        oracle.check(&obj_arr, &value, expected, "array-of-object", "array");
    }

    // ── Object, closed — declared fields before unknown keys ──
    let closed_obj = ValueSchema::Object {
        fields: BTreeMap::from([
            (
                "a".to_owned(),
                FieldSchema::required(ValueSchema::Integer {
                    min: Some(0),
                    max: Some(10),
                }),
            ),
            (
                "b".to_owned(),
                FieldSchema::optional(ValueSchema::String { max_len: Some(2) }),
            ),
            ("c".to_owned(), FieldSchema::required(ValueSchema::Bool)),
        ]),
        deny_unknown: true,
    };
    for (value, expected) in [
        (json!({"a": 5, "c": true}), Ok(())),
        (json!({"a": 5, "b": "hi", "c": true}), Ok(())),
        (
            json!({"a": 5, "b": "hij", "c": true}),
            Err(viol("args.b", "longer than 2 chars")),
        ),
        (
            json!({"a": 5, "c": true, "extra": 1}),
            Err(viol("args.extra", "unknown field")),
        ),
        (
            json!({"a": 5, "c": true, "zzz": 1, "aaa": 2}),
            Err(viol("args.aaa", "unknown field")),
        ),
        (
            json!({"c": true}),
            Err(viol("args.a", "missing required field")),
        ),
        (
            json!({"a": 5}),
            Err(viol("args.c", "missing required field")),
        ),
        (
            json!({"b": "x"}),
            Err(viol("args.a", "missing required field")),
        ),
        (
            json!({"a": "x", "c": true}),
            Err(viol("args.a", "expected an integer")),
        ),
        (
            json!({"a": 5, "c": "x"}),
            Err(viol("args.c", "expected a boolean")),
        ),
        // `FieldSchema::optional` excuses absence, not null: a present
        // null is validated against the inner schema and rejected.
        (
            json!({"a": 5, "b": null, "c": true}),
            Err(viol("args.b", "expected a string")),
        ),
        // Field errors precede the unknown-key scan.
        (
            json!({"a": "bad", "c": true, "extra": 1}),
            Err(viol("args.a", "expected an integer")),
        ),
        (
            json!({"c": true, "extra": 1}),
            Err(viol("args.a", "missing required field")),
        ),
        (
            json!({"a": 5, "b": "toolong!!", "c": true, "extra": 1}),
            Err(viol("args.b", "longer than 2 chars")),
        ),
        (json!(42), Err(viol("args", "expected an object"))),
        (Value::Null, Err(viol("args", "expected an object"))),
        (json!([]), Err(viol("args", "expected an object"))),
        (json!("x"), Err(viol("args", "expected an object"))),
        (json!(true), Err(viol("args", "expected an object"))),
        (json!({}), Err(viol("args.a", "missing required field"))),
    ] {
        oracle.check(&closed_obj, &value, expected, "object-closed", "object");
    }

    // Object, open — undeclared keys pass through.
    let open_obj = ValueSchema::Object {
        fields: BTreeMap::from([(
            "x".to_owned(),
            FieldSchema::required(ValueSchema::Integer {
                min: None,
                max: None,
            }),
        )]),
        deny_unknown: false,
    };
    for (value, expected) in [
        (json!({}), Err(viol("args.x", "missing required field"))),
        (json!({"x": 1}), Ok(())),
        (json!({"x": 1, "anything": {}}), Ok(())),
        (json!({"x": 1, "nested": {"deep": [1, 2]}}), Ok(())),
        (
            json!({"x": "bad", "extra": 1}),
            Err(viol("args.x", "expected an integer")),
        ),
    ] {
        oracle.check(&open_obj, &value, expected, "object-open", "object");
    }

    // Empty field sets at both deny_unknown poles.
    let empty_closed = ValueSchema::Object {
        fields: BTreeMap::new(),
        deny_unknown: true,
    };
    for (value, expected) in [
        (json!({}), Ok(())),
        (json!({"x": 1}), Err(viol("args.x", "unknown field"))),
        (
            json!({"b": 1, "a": 2}),
            Err(viol("args.a", "unknown field")),
        ),
    ] {
        oracle.check(
            &empty_closed,
            &value,
            expected,
            "object-empty-closed",
            "object",
        );
    }
    let empty_open = ValueSchema::Object {
        fields: BTreeMap::new(),
        deny_unknown: false,
    };
    for (value, expected) in [(json!({}), Ok(())), (json!({"x": 1, "y": [1]}), Ok(()))] {
        oracle.check(&empty_open, &value, expected, "object-empty-open", "object");
    }

    // ── Optional — null short-circuits, everything else delegates ──
    let opt_int = ValueSchema::Optional(Box::new(ValueSchema::Integer {
        min: Some(0),
        max: None,
    }));
    for (value, expected) in [
        (Value::Null, Ok(())),
        (json!(5), Ok(())),
        (json!(0), Ok(())),
        (json!(-1), Err(viol("args", "below minimum 0"))),
        (json!("x"), Err(viol("args", "expected an integer"))),
        (json!(true), Err(viol("args", "expected an integer"))),
        (json!([]), Err(viol("args", "expected an integer"))),
    ] {
        oracle.check(&opt_int, &value, expected, "optional-int", "optional");
    }

    let opt_obj = ValueSchema::Optional(Box::new(ValueSchema::Object {
        fields: BTreeMap::from([(
            "n".to_owned(),
            FieldSchema::required(ValueSchema::Integer {
                min: None,
                max: None,
            }),
        )]),
        deny_unknown: true,
    }));
    for (value, expected) in [
        (Value::Null, Ok(())),
        (json!({}), Err(viol("args.n", "missing required field"))),
        (json!({"n": 1}), Ok(())),
        (
            json!({"n": 1, "zz": 2}),
            Err(viol("args.zz", "unknown field")),
        ),
        (json!(42), Err(viol("args", "expected an object"))),
    ] {
        oracle.check(&opt_obj, &value, expected, "optional-object", "optional");
    }

    // Optional(Optional(_)) — the outer null check wins first.
    let opt_opt = ValueSchema::Optional(Box::new(ValueSchema::Optional(Box::new(
        ValueSchema::Integer {
            min: None,
            max: None,
        },
    ))));
    for (value, expected) in [
        (Value::Null, Ok(())),
        (json!(5), Ok(())),
        (json!("x"), Err(viol("args", "expected an integer"))),
        (json!(true), Err(viol("args", "expected an integer"))),
    ] {
        oracle.check(&opt_opt, &value, expected, "optional-optional", "optional");
    }

    // ── TimeRange — domain tag, typed domain error, unchecked extras ──
    let sn_range = ValueSchema::TimeRange {
        domain: TimeDomain::SourceNative,
    };
    let range_obj_reason = "expected a {domain,start,len} range object";
    for (value, expected) in [
        (
            json!({"domain": "source-native", "start": 0, "len": 480}),
            Ok(()),
        ),
        // `start` is never range-checked; `len` only needs to be > 0.
        (
            json!({"domain": "source-native", "start": -5, "len": 1}),
            Ok(()),
        ),
        (
            json!({"domain": "source-native", "start": 0, "len": 1}),
            Ok(()),
        ),
        (
            json!({"domain": "source-native", "start": 0, "len": 0}),
            Err(viol("args.len", "must be positive")),
        ),
        (
            json!({"domain": "source-native", "start": 0, "len": -3}),
            Err(viol("args.len", "must be positive")),
        ),
        (
            json!({"domain": "source-native", "start": 0, "len": 1.5}),
            Err(viol("args.len", "expected an integer")),
        ),
        (
            json!({"domain": "source-native", "start": 0, "len": "480"}),
            Err(viol("args.len", "expected an integer")),
        ),
        (
            json!({"domain": "source-native", "start": 0}),
            Err(viol("args.len", "expected an integer")),
        ),
        (
            json!({"domain": "source-native", "len": 5}),
            Err(viol("args.start", "expected an integer")),
        ),
        (
            json!({"domain": "source-native", "start": "x", "len": 5}),
            Err(viol("args.start", "expected an integer")),
        ),
        (
            json!({"domain": "source-native", "start": 1.5, "len": 5}),
            Err(viol("args.start", "expected an integer")),
        ),
        (
            json!({"domain": "source-native", "start": null, "len": 5}),
            Err(viol("args.start", "expected an integer")),
        ),
        // Domain tag is read before start/len; a wrong-but-known domain
        // is the typed WrongTimeDomain, an unknown tag a plain violation.
        (
            json!({"start": 0, "len": 5}),
            Err(viol("args.domain", "missing domain tag")),
        ),
        (
            json!({"domain": 42, "start": 0, "len": 5}),
            Err(viol("args.domain", "missing domain tag")),
        ),
        (
            json!({"domain": "media", "start": 0, "len": 5}),
            Err(wrong_domain(TimeDomain::SourceNative, TimeDomain::Media)),
        ),
        (
            json!({"domain": "project-musical", "start": 0, "len": 5}),
            Err(wrong_domain(
                TimeDomain::SourceNative,
                TimeDomain::ProjectMusical,
            )),
        ),
        (
            json!({"domain": "bogus", "start": 0, "len": 5}),
            Err(viol("args.domain", "unknown time domain: bogus")),
        ),
        (
            json!({"domain": "Source-Native", "start": 0, "len": 5}),
            Err(viol("args.domain", "unknown time domain: Source-Native")),
        ),
        // Unknown members of the range object are ignored entirely.
        (
            json!({"domain": "source-native", "start": 0, "len": 5, "extra": 9}),
            Ok(()),
        ),
        (
            json!({"domain": "source-native", "start": 0, "len": 5, "domain2": "x"}),
            Ok(()),
        ),
        // Empty object: the domain tag is checked first.
        (json!({}), Err(viol("args.domain", "missing domain tag"))),
        // Domain mismatch is reported before missing start/len.
        (
            json!({"domain": "media"}),
            Err(wrong_domain(TimeDomain::SourceNative, TimeDomain::Media)),
        ),
        (json!(42), Err(viol("args", range_obj_reason))),
        (Value::Null, Err(viol("args", range_obj_reason))),
        (json!([]), Err(viol("args", range_obj_reason))),
        (json!("x"), Err(viol("args", range_obj_reason))),
        (json!(true), Err(viol("args", range_obj_reason))),
    ] {
        oracle.check(&sn_range, &value, expected, "time-range-sn", "time-range");
    }

    // The expected domain is schema data: the other two domains flip
    // the WrongTimeDomain direction.
    let pm_range = ValueSchema::TimeRange {
        domain: TimeDomain::ProjectMusical,
    };
    for (value, expected) in [
        (
            json!({"domain": "project-musical", "start": 0, "len": 1}),
            Ok(()),
        ),
        (
            json!({"domain": "source-native", "start": 0, "len": 1}),
            Err(wrong_domain(
                TimeDomain::ProjectMusical,
                TimeDomain::SourceNative,
            )),
        ),
        (
            json!({"domain": "media", "start": 0, "len": 1}),
            Err(wrong_domain(TimeDomain::ProjectMusical, TimeDomain::Media)),
        ),
    ] {
        oracle.check(&pm_range, &value, expected, "time-range-pm", "time-range");
    }
    let media_range = ValueSchema::TimeRange {
        domain: TimeDomain::Media,
    };
    for (value, expected) in [
        (json!({"domain": "media", "start": 0, "len": 1}), Ok(())),
        (
            json!({"domain": "project-musical", "start": 0, "len": 1}),
            Err(wrong_domain(TimeDomain::Media, TimeDomain::ProjectMusical)),
        ),
        (
            json!({"domain": "source-native", "start": 0, "len": 1}),
            Err(wrong_domain(TimeDomain::Media, TimeDomain::SourceNative)),
        ),
    ] {
        oracle.check(
            &media_range,
            &value,
            expected,
            "time-range-media",
            "time-range",
        );
    }

    // ── Composition — bounded nesting and first-error ordering ──
    // Object in object: paths compose `args.outer.inner`.
    let nested_obj = ValueSchema::Object {
        fields: BTreeMap::from([(
            "outer".to_owned(),
            FieldSchema::required(ValueSchema::Object {
                fields: BTreeMap::from([(
                    "inner".to_owned(),
                    FieldSchema::required(ValueSchema::Integer {
                        min: Some(1),
                        max: None,
                    }),
                )]),
                deny_unknown: true,
            }),
        )]),
        deny_unknown: true,
    };
    for (value, expected) in [
        (json!({"outer": {"inner": 5}}), Ok(())),
        (
            json!({"outer": {"inner": 0}}),
            Err(viol("args.outer.inner", "below minimum 1")),
        ),
        (
            json!({"outer": {"inner": "x"}}),
            Err(viol("args.outer.inner", "expected an integer")),
        ),
        (
            json!({"outer": {}}),
            Err(viol("args.outer.inner", "missing required field")),
        ),
        (
            json!({"outer": {"inner": 5, "zz": 1}}),
            Err(viol("args.outer.zz", "unknown field")),
        ),
        (
            json!({"outer": {"inner": 5}, "top_extra": 1}),
            Err(viol("args.top_extra", "unknown field")),
        ),
        (
            json!({"outer": 42}),
            Err(viol("args.outer", "expected an object")),
        ),
        (json!({}), Err(viol("args.outer", "missing required field"))),
    ] {
        oracle.check(
            &nested_obj,
            &value,
            expected,
            "compose-nested-obj",
            "compose",
        );
    }

    // Object holding a bounded array of objects.
    let obj_arr_field = ValueSchema::Object {
        fields: BTreeMap::from([(
            "items".to_owned(),
            FieldSchema::required(ValueSchema::Array {
                item: Box::new(ValueSchema::Object {
                    fields: BTreeMap::from([(
                        "n".to_owned(),
                        FieldSchema::required(ValueSchema::Integer {
                            min: Some(1),
                            max: None,
                        }),
                    )]),
                    deny_unknown: true,
                }),
                max_len: Some(2),
            }),
        )]),
        deny_unknown: false,
    };
    for (value, expected) in [
        (json!({"items": [{"n": 1}, {"n": 2}]}), Ok(())),
        (
            json!({"items": [{"n": 1}, {"n": 0}]}),
            Err(viol("args.items[1].n", "below minimum 1")),
        ),
        (
            json!({"items": [{"n": 1, "zz": 9}]}),
            Err(viol("args.items[0].zz", "unknown field")),
        ),
        (
            json!({"items": [{"n": 1}, {"n": 2}, {"n": 3}]}),
            Err(viol("args.items", "more than 2 elements")),
        ),
        (
            json!({"items": "x"}),
            Err(viol("args.items", "expected an array")),
        ),
        (json!({}), Err(viol("args.items", "missing required field"))),
    ] {
        oracle.check(
            &obj_arr_field,
            &value,
            expected,
            "compose-obj-arr",
            "compose",
        );
    }

    // Three levels: object → array → object field.
    let deep = ValueSchema::Object {
        fields: BTreeMap::from([(
            "a".to_owned(),
            FieldSchema::required(ValueSchema::Object {
                fields: BTreeMap::from([(
                    "b".to_owned(),
                    FieldSchema::required(ValueSchema::Array {
                        item: Box::new(ValueSchema::Object {
                            fields: BTreeMap::from([(
                                "c".to_owned(),
                                FieldSchema::required(ValueSchema::Integer {
                                    min: Some(5),
                                    max: None,
                                }),
                            )]),
                            deny_unknown: false,
                        }),
                        max_len: None,
                    }),
                )]),
                deny_unknown: false,
            }),
        )]),
        deny_unknown: false,
    };
    for (value, expected) in [
        (
            json!({"a": {"b": [{"c": 9}, {"c": 3}]}}),
            Err(viol("args.a.b[1].c", "below minimum 5")),
        ),
        (json!({"a": {"b": [{"c": 9}, {"c": 10, "zz": 1}]}}), Ok(())),
        (json!({"a": {"b": []}}), Ok(())),
        (
            json!({"a": {"b": [{"c": "x"}]}}),
            Err(viol("args.a.b[0].c", "expected an integer")),
        ),
    ] {
        oracle.check(&deep, &value, expected, "compose-deep", "compose");
    }

    // Optional(Object) as an object field — absent/null/inner rules.
    let opt_field_obj = ValueSchema::Object {
        fields: BTreeMap::from([(
            "maybe".to_owned(),
            FieldSchema::optional(ValueSchema::Optional(Box::new(ValueSchema::Object {
                fields: BTreeMap::from([(
                    "n".to_owned(),
                    FieldSchema::required(ValueSchema::Integer {
                        min: None,
                        max: None,
                    }),
                )]),
                deny_unknown: true,
            }))),
        )]),
        deny_unknown: true,
    };
    for (value, expected) in [
        (json!({}), Ok(())),
        (json!({"maybe": null}), Ok(())),
        (
            json!({"maybe": {}}),
            Err(viol("args.maybe.n", "missing required field")),
        ),
        (json!({"maybe": {"n": 1}}), Ok(())),
        (
            json!({"maybe": {"n": 1, "zz": 9}}),
            Err(viol("args.maybe.zz", "unknown field")),
        ),
        (
            json!({"maybe": 42}),
            Err(viol("args.maybe", "expected an object")),
        ),
        (json!({"zz": 1}), Err(viol("args.zz", "unknown field"))),
    ] {
        oracle.check(
            &opt_field_obj,
            &value,
            expected,
            "compose-opt-field",
            "compose",
        );
    }

    // Multi-violation ordering: fields are checked in schema (sorted)
    // order, not document order — `a` always reports before `z`.
    let ordered = ValueSchema::Object {
        fields: BTreeMap::from([
            (
                "a".to_owned(),
                FieldSchema::required(ValueSchema::Integer {
                    min: Some(1),
                    max: None,
                }),
            ),
            ("z".to_owned(), FieldSchema::required(ValueSchema::Bool)),
        ]),
        deny_unknown: false,
    };
    for (value, expected) in [
        (
            json!({"a": 0, "z": "bad"}),
            Err(viol("args.a", "below minimum 1")),
        ),
        (
            json!({"z": "bad", "a": 0}),
            Err(viol("args.a", "below minimum 1")),
        ),
        (
            json!({"a": 5, "z": "bad"}),
            Err(viol("args.z", "expected a boolean")),
        ),
        (json!({"a": 5, "z": true}), Ok(())),
        (
            json!({"z": true}),
            Err(viol("args.a", "missing required field")),
        ),
    ] {
        oracle.check(&ordered, &value, expected, "compose-order", "compose");
    }

    // Reachability: every declared variant must reach both sides, and
    // the closed error set must hold (any other variant panics inside
    // `check`).
    assert_eq!(oracle.rows, 221, "validate oracle row count drifted");
    assert_eq!(
        oracle.variants,
        VALIDATE_VARIANTS.iter().copied().collect::<BTreeSet<_>>()
    );
    assert_eq!(oracle.composition_rows, 30, "composition row count drifted");
    for variant in VALIDATE_VARIANTS {
        assert!(
            oracle.variant_accepts.get(variant).copied().unwrap_or(0) > 0,
            "variant {variant} never accepted"
        );
        assert!(
            oracle.variant_rejects.get(variant).copied().unwrap_or(0) > 0,
            "variant {variant} never rejected"
        );
    }
    assert!(
        oracle.violations > 0,
        "SchemaViolation rows must be reachable"
    );
    assert!(
        oracle.typed_errors > 0,
        "typed-error rows must be reachable"
    );
}

// ── oracle 2: Gateway::bind args-schema pipeline ──
//
// One atomic action is `Gateway::parse_wire` + `Gateway::bind` over
// one immutable wire `Value`. `parse_wire` must succeed for every row
// (parse semantics are slices 43/44's boundary); `bind` produces the
// expectation under test.

/// Handwritten bind expectation.
#[derive(Clone, Debug)]
enum BindExpected {
    Ok,
    Err(GatewayError),
}

/// One args-mutation oracle row: mutate the wire args object in place,
/// then bind and compare the outcome.
type ArgsMutation = (fn(&mut Value), BindExpected, &'static str);

/// Pipeline stage tags — which bind stage produced the row's outcome.
/// The final reachability assert requires every stage to have won at
/// least once, which is the ordering proof.
const BIND_STAGES: &[&str] = &[
    "accept",
    "args",
    "capability",
    "consistency",
    "project",
    "refs",
    "schema",
    "target",
];

/// Schema-selection case tags for the fixture/test-local matrix.
const BIND_CASES: &[&str] = &[
    "add-note-1.0",
    "add-note-1.1",
    "add-note-1.2",
    "add-note-2.0",
    "cap-disabled",
    "cap-unknown",
    "cap-version-exact",
    "create-source-1.0",
    "render-export-1.0",
    "schema-unknown",
    "schema-wrong-name",
    "source-notes-1.0",
    "test-local-1.0",
    "transport-1.0",
];

/// `GatewayError` codes the oracle's rows produce — the bind-reachable
/// closed set `code_name` names, minus `"unlisted"`. Pinned exactly so
/// a gained or lost code fails as drift.
const BIND_CODES: &[&str] = &[
    "ConsistencyNotAllowed",
    "IncompatibleSchema",
    "InvalidId",
    "MalformedRequest",
    "SchemaViolation",
    "TargetRequired",
    "TargetShapeMismatch",
    "Unavailable",
    "UnknownCapability",
    "UnknownResourceKind",
    "UnknownSchema",
    "UnsupportedCapabilityVersion",
    "UnsupportedSchemaVersion",
    "WrongResourceKind",
    "WrongTimeDomain",
];

#[derive(Default)]
struct BindOracle {
    rows: usize,
    accepts: usize,
    errors: usize,
    stages: BTreeSet<&'static str>,
    cases: BTreeSet<&'static str>,
    codes: BTreeSet<&'static str>,
}

/// The bind-reachable error set — anything outside it is a contract
/// violation raised inside `check` (recorded as "unlisted" and
/// asserted absent at the end).
fn code_name(err: &GatewayError) -> &'static str {
    match err {
        GatewayError::UnknownCapability { .. } => "UnknownCapability",
        GatewayError::UnsupportedCapabilityVersion { .. } => "UnsupportedCapabilityVersion",
        GatewayError::Unavailable { .. } => "Unavailable",
        GatewayError::UnknownSchema { .. } => "UnknownSchema",
        GatewayError::UnsupportedSchemaVersion { .. } => "UnsupportedSchemaVersion",
        GatewayError::IncompatibleSchema { .. } => "IncompatibleSchema",
        GatewayError::InvalidId { .. } => "InvalidId",
        GatewayError::UnknownResourceKind { .. } => "UnknownResourceKind",
        GatewayError::WrongResourceKind { .. } => "WrongResourceKind",
        GatewayError::WrongTimeDomain { .. } => "WrongTimeDomain",
        GatewayError::TargetRequired => "TargetRequired",
        GatewayError::UnexpectedTarget => "UnexpectedTarget",
        GatewayError::TargetShapeMismatch { .. } => "TargetShapeMismatch",
        GatewayError::ConsistencyNotAllowed { .. } => "ConsistencyNotAllowed",
        GatewayError::SchemaViolation { .. } => "SchemaViolation",
        GatewayError::MalformedRequest { .. } => "MalformedRequest",
        _ => "unlisted",
    }
}

impl BindOracle {
    /// Ok-path field contract: args are stored verbatim, the *requested*
    /// schema/capability refs are echoed (never the declared ones),
    /// and the trusted-caller/ref fields pass through untouched.
    fn check_ok_fields(req: &synvelis_gateway::request::OperationRequest, wire: &Value, ctx: &str) {
        let expected_args = wire.get("args").cloned().unwrap_or(Value::Null);
        assert_eq!(req.args(), &expected_args, "args echo drifted at {ctx}");

        let schema = &wire["schema"];
        let expected_schema = SchemaRef::new(
            schema["name"].as_str().expect("schema name"),
            u32::try_from(schema["version"]["major"].as_u64().expect("schema major"))
                .expect("schema major fits u32"),
            u32::try_from(schema["version"]["minor"].as_u64().expect("schema minor"))
                .expect("schema minor fits u32"),
        );
        assert_eq!(
            req.input_schema(),
            &expected_schema,
            "input_schema must echo the requested ref at {ctx}"
        );

        let capability = &wire["capability"];
        let expected_capability = CapabilityRef {
            id: CapabilityId::new(capability["id"].as_str().expect("capability id"))
                .expect("capability id literal"),
            version: CapabilityVersion::new(
                u32::try_from(
                    capability["version"]["major"]
                        .as_u64()
                        .expect("capability major"),
                )
                .expect("capability major fits u32"),
                u32::try_from(
                    capability["version"]["minor"]
                        .as_u64()
                        .expect("capability minor"),
                )
                .expect("capability minor fits u32"),
            ),
        };
        assert_eq!(
            req.capability(),
            &expected_capability,
            "capability must echo the requested ref at {ctx}"
        );
        assert_eq!(
            req.project().to_tagged(),
            wire["project"].as_str().expect("project"),
            "project must echo the tagged id at {ctx}"
        );
        assert_eq!(
            req.request_id().as_str(),
            wire["request_id"].as_str().expect("request_id"),
            "request_id must echo at {ctx}"
        );
        assert_eq!(
            req.caller().principal(),
            &agent_principal(),
            "caller principal must come from the trusted adapter at {ctx}"
        );
        assert_eq!(
            req.task().map(TaskRef::as_str),
            wire.get("task").and_then(Value::as_str),
            "task ref must pass through at {ctx}"
        );
        assert_eq!(
            req.grant().map(GrantRef::as_str),
            wire.get("grant").and_then(Value::as_str),
            "grant ref must pass through at {ctx}"
        );
        assert_eq!(
            req.idempotency().map(IdempotencyKey::as_str),
            wire.get("idempotency_key").and_then(Value::as_str),
            "idempotency key must pass through at {ctx}"
        );
    }

    #[allow(clippy::too_many_arguments)] // one row mirrors the wire fields; a params struct would obscure the table
    #[allow(clippy::needless_pass_by_value)] // each row constructs its expected outcome inline
    fn check(
        &mut self,
        gw: &mut Gateway,
        caller: &CallerIdentity,
        wire: &Value,
        expected: BindExpected,
        ctx: &str,
        stage: &'static str,
        case: Option<&'static str>,
    ) -> Option<OperationRequest> {
        self.rows += 1;
        self.stages.insert(stage);
        if let Some(case) = case {
            self.cases.insert(case);
        }
        let parsed = Gateway::parse_wire(wire)
            .unwrap_or_else(|e| panic!("oracle wire failed to parse at {ctx}: {e:?}"));
        let actual = gw.bind(parsed, caller.clone());
        match (&expected, &actual) {
            (BindExpected::Ok, Ok(req)) => {
                self.accepts += 1;
                Self::check_ok_fields(req, wire, ctx);
            }
            (BindExpected::Err(want), Err(envelope)) => {
                assert_eq!(
                    &envelope.code, want,
                    "bind error mismatch at {ctx}: wire {wire}"
                );
                self.errors += 1;
                self.codes.insert(code_name(&envelope.code));
            }
            (want, got) => {
                let got_desc = match got {
                    Ok(_) => "Ok(..)".to_owned(),
                    Err(envelope) => format!("Err({:?})", envelope.code),
                };
                panic!(
                    "bind oracle mismatch at {ctx}: expected {want:?}, got {got_desc} for wire {wire}"
                );
            }
        }
        actual.ok()
    }
}

// ── wire builders ──

fn capability_target() -> Value {
    json!({"shape": "resource", "kind": "source", "id": source_tagged()})
}

fn create_target() -> Value {
    json!({"shape": "create", "parent_kind": "project", "parent": project_tagged(), "creates": "source"})
}

fn expected_revision() -> Value {
    json!({"kind": "expected-revision", "revision": 10})
}

fn unconditional() -> Value {
    json!({"kind": "unconditional"})
}

fn latest() -> Value {
    json!({"kind": "latest"})
}

fn add_note_args() -> Value {
    json!({
        "key": 60,
        "velocity": 100,
        "position": {"domain": "source-native", "start": 240, "len": 480},
    })
}

/// A wire `Value` for the fixture/test-local capabilities. `args` is
/// always inserted (possibly `Value::Null`); remove the key
/// afterwards for the absent-args rows.
#[allow(clippy::too_many_arguments)] // one builder arg per wire field keeps call sites readable
#[allow(clippy::needless_pass_by_value)] // consistency/target/args are json fragments owned per call
fn wire_json(
    capability: &str,
    cap_minor: u32,
    schema_name: &str,
    schema_major: u32,
    schema_minor: u32,
    target: Option<Value>,
    args: Value,
    consistency: Value,
) -> Value {
    let mut wire = json!({
        "request_id": "sv659-slice45-oracle",
        "capability": {"id": capability, "version": {"major": 1, "minor": cap_minor}},
        "schema": {"name": schema_name, "version": {"major": schema_major, "minor": schema_minor}},
        "project": project_tagged(),
        "consistency": consistency,
    });
    if let Some(target) = target {
        wire.as_object_mut()
            .expect("wire is an object")
            .insert("target".to_owned(), target);
    }
    wire.as_object_mut()
        .expect("wire is an object")
        .insert("args".to_owned(), args);
    wire
}

fn add_note_wire(schema_minor: u32, args: Value) -> Value {
    wire_json(
        "synvelis.midi.add-note",
        1,
        "synvelis.midi.add-note.input",
        1,
        schema_minor,
        Some(capability_target()),
        args,
        expected_revision(),
    )
}

fn transport_wire(args: Value) -> Value {
    wire_json(
        "synvelis.transport.set-position",
        0,
        "synvelis.transport.set-position.input",
        1,
        0,
        None,
        args,
        unconditional(),
    )
}

fn create_source_wire(args: Value) -> Value {
    wire_json(
        "synvelis.midi.create-source",
        0,
        "synvelis.midi.create-source.input",
        1,
        0,
        Some(create_target()),
        args,
        expected_revision(),
    )
}

fn source_notes_wire(args: Value, consistency: Value) -> Value {
    wire_json(
        "synvelis.context.source-notes",
        0,
        "synvelis.context.source-notes.input",
        1,
        0,
        Some(capability_target()),
        args,
        consistency,
    )
}

fn render_export_wire(args: Value) -> Value {
    wire_json(
        "synvelis.job.render-export",
        0,
        "synvelis.job.render-export.input",
        1,
        0,
        None,
        args,
        unconditional(),
    )
}

fn matrix_wire(args: Value) -> Value {
    wire_json(
        "synvelis.test.args-matrix",
        0,
        "synvelis.test.args-matrix.input",
        1,
        0,
        None,
        args,
        unconditional(),
    )
}

fn disabled_wire(args: Value) -> Value {
    wire_json(
        "synvelis.test.disabled",
        0,
        "synvelis.test.disabled.input",
        1,
        0,
        None,
        args,
        unconditional(),
    )
}

// ── test-local capability registrations ──
//
// The fixtures exercise Integer/TimeRange/Enum/Object(deny) but not
// Bool/Number/String/Id/Array/Optional/nested-open-object — the
// args-matrix capability carries one schema covering every remaining
// variant so the bind seam proves validation reaches all of them.
// The disabled capability pins the availability gate's precedence.

fn matrix_fields() -> BTreeMap<String, FieldSchema> {
    let mut fields = BTreeMap::new();
    fields.insert("flag".to_owned(), FieldSchema::required(ValueSchema::Bool));
    fields.insert(
        "ratio".to_owned(),
        FieldSchema::optional(ValueSchema::Number),
    );
    fields.insert(
        "label".to_owned(),
        FieldSchema::required(ValueSchema::String { max_len: Some(4) }),
    );
    fields.insert(
        "ref_id".to_owned(),
        FieldSchema::optional(ValueSchema::Id {
            kind: ResourceKind::Source,
        }),
    );
    fields.insert(
        "notes".to_owned(),
        FieldSchema::optional(ValueSchema::Array {
            item: Box::new(ValueSchema::Integer {
                min: None,
                max: None,
            }),
            max_len: Some(3),
        }),
    );
    fields.insert(
        "maybe".to_owned(),
        FieldSchema::optional(ValueSchema::Optional(Box::new(ValueSchema::Integer {
            min: Some(0),
            max: None,
        }))),
    );
    fields.insert(
        "inner".to_owned(),
        FieldSchema::optional(ValueSchema::Object {
            fields: BTreeMap::from([(
                "n".to_owned(),
                FieldSchema::required(ValueSchema::Integer {
                    min: Some(1),
                    max: None,
                }),
            )]),
            deny_unknown: true,
        }),
    );
    fields.insert(
        "open".to_owned(),
        FieldSchema::optional(ValueSchema::Object {
            fields: BTreeMap::from([(
                "x".to_owned(),
                FieldSchema::required(ValueSchema::Integer {
                    min: None,
                    max: None,
                }),
            )]),
            deny_unknown: false,
        }),
    );
    fields
}

fn test_descriptor(
    id: &str,
    input_schema: SchemaRef,
    availability: Availability,
) -> CapabilityDescriptor {
    CapabilityDescriptor {
        id: CapabilityId::new(id).expect("literal capability id"),
        version: CapabilityVersion::new(1, 0),
        domain: OperationDomain::RuntimeControl,
        input_schema,
        output_schema: SchemaRef::new(format!("{id}.output"), 1, 0),
        target: TargetContract::None,
        effect_bound: EffectSet::new(),
        required_permissions: PermissionSet::new(),
        data_access: DataAccessSet::new(),
        execution: ExecutionContract::Sync,
        availability,
    }
}

#[allow(clippy::result_large_err)] // mirrors the gateway signature
fn register_test_capabilities(gw: &mut Gateway) -> Result<(), ErrorEnvelope> {
    gw.schemas_mut().register(
        "synvelis.test.args-matrix.input",
        SchemaVersion::new(1, 0),
        ValueSchema::Object {
            fields: matrix_fields(),
            deny_unknown: true,
        },
    )?;
    gw.schemas_mut().register(
        "synvelis.test.args-matrix.output",
        SchemaVersion::new(1, 0),
        ValueSchema::Object {
            fields: BTreeMap::new(),
            deny_unknown: false,
        },
    )?;
    gw.schemas_mut().register(
        "synvelis.test.disabled.input",
        SchemaVersion::new(1, 0),
        ValueSchema::Object {
            fields: BTreeMap::new(),
            deny_unknown: false,
        },
    )?;
    gw.schemas_mut().register(
        "synvelis.test.disabled.output",
        SchemaVersion::new(1, 0),
        ValueSchema::Object {
            fields: BTreeMap::new(),
            deny_unknown: false,
        },
    )?;
    gw.register_capability(
        test_descriptor(
            "synvelis.test.args-matrix",
            SchemaRef::new("synvelis.test.args-matrix.input", 1, 0),
            Availability::Available,
        ),
        None,
    )?;
    gw.register_capability(
        test_descriptor(
            "synvelis.test.disabled",
            SchemaRef::new("synvelis.test.disabled.input", 1, 0),
            Availability::Disabled {
                reason: "slice45 disabled fixture".to_owned(),
            },
        ),
        None,
    )?;
    Ok(())
}

/// Deterministic finite explicit-state oracle for the
/// `Gateway::bind` args-schema pipeline — the bind half of the
/// slice-45 boundary.
///
/// The finite state is: schema selection across every fixture
/// capability plus the two test-local ones (resolution, exact
/// capability-version match, declared-minor compatibility,
/// unsupported/incompatible/unknown schema names); pipeline ordering
/// where each earlier stage must preempt args validation and args
/// validation must preempt task/grant/idempotency ref construction;
/// args presence/shape at the wire boundary; fixture schema semantics
/// through the public seam; and the test-local variant matrix proving
/// every `ValueSchema` variant reaches `bind`. Excluded: invoke,
/// authorization, executor behavior, and product-wide guarantees.
#[allow(clippy::too_many_lines)] // exhaustive finite table stays in one oracle for auditability
#[test]
fn bind_args_schema_explicit_state_oracle() {
    let mut oracle = BindOracle::default();
    let mut gw = fixture_gateway();
    register_test_capabilities(&mut gw).expect("test capability registration");
    let caller = agent_caller();

    // ── schema selection: requested version drives validation ──
    // add-note declares input@1.1; the wire may speak 1.0 or 1.1.
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(0, add_note_args()),
        BindExpected::Ok,
        "add-note schema 1.0 accepts the v1.0 args",
        "accept",
        Some("add-note-1.0"),
    );
    // v1.1-only field `off_velocity` is an unknown field under 1.0 —
    // the *requested* schema validates, not the declared one.
    let mut v11_args = add_note_args();
    v11_args
        .as_object_mut()
        .expect("args object")
        .insert("off_velocity".to_owned(), json!(60));
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(0, v11_args.clone()),
        BindExpected::Err(viol("args.off_velocity", "unknown field")),
        "add-note schema 1.0 rejects the v1.1-only field",
        "args",
        Some("add-note-1.0"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(1, v11_args.clone()),
        BindExpected::Ok,
        "add-note schema 1.1 accepts the v1.1 args",
        "accept",
        Some("add-note-1.1"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(1, add_note_args()),
        BindExpected::Ok,
        "add-note schema 1.1 accepts the v1.0 args (optional field absent)",
        "accept",
        Some("add-note-1.1"),
    );
    let mut over_off = add_note_args();
    over_off
        .as_object_mut()
        .expect("args object")
        .insert("off_velocity".to_owned(), json!(200));
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(1, over_off),
        BindExpected::Err(viol("args.off_velocity", "above maximum 127")),
        "add-note off_velocity bound",
        "args",
        Some("add-note-1.1"),
    );
    // A present-null optional *field* is validated, not excused —
    // only ValueSchema::Optional accepts null.
    let mut null_off = add_note_args();
    null_off
        .as_object_mut()
        .expect("args object")
        .insert("off_velocity".to_owned(), Value::Null);
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(1, null_off),
        BindExpected::Err(viol("args.off_velocity", "expected an integer")),
        "add-note off_velocity present-null is not absence",
        "args",
        Some("add-note-1.1"),
    );
    // Schema 2.0 is registered but incompatible with declared 1.1.
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.add-note",
            1,
            "synvelis.midi.add-note.input",
            2,
            0,
            Some(capability_target()),
            json!({"note": {"pitch": 60, "on": 0}}),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::IncompatibleSchema {
            name: "synvelis.midi.add-note.input".to_owned(),
            requested: SchemaVersion::new(2, 0),
            declared: SchemaVersion::new(1, 1),
        }),
        "add-note schema 2.0 is registered but incompatible",
        "schema",
        Some("add-note-2.0"),
    );
    // Compatibility is checked before args: even valid v2.0 args
    // never reach validation.
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.add-note",
            1,
            "synvelis.midi.add-note.input",
            2,
            0,
            Some(capability_target()),
            add_note_args(),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::IncompatibleSchema {
            name: "synvelis.midi.add-note.input".to_owned(),
            requested: SchemaVersion::new(2, 0),
            declared: SchemaVersion::new(1, 1),
        }),
        "add-note schema 2.0 rejects before args",
        "schema",
        Some("add-note-2.0"),
    );
    // 1.2 is not a registered version — supported lists every
    // registered version in order.
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(2, add_note_args()),
        BindExpected::Err(GatewayError::UnsupportedSchemaVersion {
            name: "synvelis.midi.add-note.input".to_owned(),
            requested: SchemaVersion::new(1, 2),
            supported: vec![
                SchemaVersion::new(1, 0),
                SchemaVersion::new(1, 1),
                SchemaVersion::new(2, 0),
            ],
        }),
        "add-note schema 1.2 unsupported",
        "schema",
        Some("add-note-1.2"),
    );
    // A registered *output* schema name resolves but is incompatible
    // with the declared input schema — name equality is required.
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.add-note",
            1,
            "synvelis.midi.add-note.output",
            1,
            0,
            Some(capability_target()),
            add_note_args(),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::IncompatibleSchema {
            name: "synvelis.midi.add-note.output".to_owned(),
            requested: SchemaVersion::new(1, 0),
            declared: SchemaVersion::new(1, 1),
        }),
        "add-note output schema name is incompatible",
        "schema",
        Some("schema-wrong-name"),
    );
    // A different capability's input schema name also resolves but
    // mismatches.
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.add-note",
            1,
            "synvelis.transport.set-position.input",
            1,
            0,
            Some(capability_target()),
            add_note_args(),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::IncompatibleSchema {
            name: "synvelis.transport.set-position.input".to_owned(),
            requested: SchemaVersion::new(1, 0),
            declared: SchemaVersion::new(1, 1),
        }),
        "foreign input schema name is incompatible",
        "schema",
        Some("schema-wrong-name"),
    );
    // Unknown schema name — checked before version.
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.add-note",
            1,
            "synvelis.nope.input",
            9,
            9,
            Some(capability_target()),
            add_note_args(),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::UnknownSchema {
            name: "synvelis.nope.input".to_owned(),
        }),
        "unknown schema name beats version",
        "schema",
        Some("schema-unknown"),
    );

    // ── remaining fixture capabilities, one Ok row each ──
    oracle.check(
        &mut gw,
        &caller,
        &transport_wire(json!({"action": "play"})),
        BindExpected::Ok,
        "transport binds",
        "accept",
        Some("transport-1.0"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &create_source_wire(json!({"division": 480})),
        BindExpected::Ok,
        "create-source binds",
        "accept",
        Some("create-source-1.0"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &source_notes_wire(
            json!({"range": {"domain": "source-native", "start": 0, "len": 10}}),
            latest(),
        ),
        BindExpected::Ok,
        "source-notes binds under latest",
        "accept",
        Some("source-notes-1.0"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &render_export_wire(json!({"format": "wav"})),
        BindExpected::Ok,
        "render-export binds",
        "accept",
        Some("render-export-1.0"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &matrix_wire(json!({"flag": true, "label": "ok"})),
        BindExpected::Ok,
        "args-matrix baseline binds",
        "accept",
        Some("test-local-1.0"),
    );

    // ── ordering: every earlier stage preempts args validation ──
    // BAD_ARGS would fail at args with "args.key missing required
    // field"; each row injects one earlier defect instead.
    let bad_args = json!({});
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.unknown",
            1,
            "synvelis.midi.add-note.input",
            1,
            1,
            Some(capability_target()),
            bad_args.clone(),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::UnknownCapability {
            id: "synvelis.midi.unknown".to_owned(),
        }),
        "unknown capability preempts args",
        "capability",
        Some("cap-unknown"),
    );
    // Capability versions are exact-match, not semver-compatible:
    // add-note is registered only at 1.1.
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.add-note",
            0,
            "synvelis.midi.add-note.input",
            1,
            1,
            Some(capability_target()),
            bad_args.clone(),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::UnsupportedCapabilityVersion {
            id: "synvelis.midi.add-note".to_owned(),
            requested: CapabilityVersion::new(1, 0),
            supported: vec![CapabilityVersion::new(1, 1)],
        }),
        "exact capability version preempts args",
        "capability",
        Some("cap-version-exact"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &disabled_wire(bad_args.clone()),
        BindExpected::Err(GatewayError::Unavailable {
            id: "synvelis.test.disabled".to_owned(),
            availability: Availability::Disabled {
                reason: "slice45 disabled fixture".to_owned(),
            },
        }),
        "unavailable capability preempts args",
        "capability",
        Some("cap-disabled"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.add-note",
            1,
            "synvelis.midi.add-note.input",
            1,
            2,
            Some(capability_target()),
            bad_args.clone(),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::UnsupportedSchemaVersion {
            name: "synvelis.midi.add-note.input".to_owned(),
            requested: SchemaVersion::new(1, 2),
            supported: vec![
                SchemaVersion::new(1, 0),
                SchemaVersion::new(1, 1),
                SchemaVersion::new(2, 0),
            ],
        }),
        "unsupported schema version preempts args",
        "schema",
        Some("add-note-1.2"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &wire_json(
            "synvelis.midi.add-note",
            1,
            "synvelis.midi.add-note.input",
            2,
            0,
            Some(capability_target()),
            bad_args.clone(),
            expected_revision(),
        ),
        BindExpected::Err(GatewayError::IncompatibleSchema {
            name: "synvelis.midi.add-note.input".to_owned(),
            requested: SchemaVersion::new(2, 0),
            declared: SchemaVersion::new(1, 1),
        }),
        "incompatible schema preempts args",
        "schema",
        Some("add-note-2.0"),
    );
    let mut bad_project = add_note_wire(1, bad_args.clone());
    bad_project["project"] = json!("bogus");
    oracle.check(
        &mut gw,
        &caller,
        &bad_project,
        BindExpected::Err(invalid_id("bogus")),
        "project id preempts args",
        "project",
        None,
    );
    // Target binding precedes args: wrong kind, wrong shape, missing
    // target, and an unparseable kind tag all win over bad args.
    let mut wrong_kind_target = add_note_wire(1, bad_args.clone());
    wrong_kind_target["target"] =
        json!({"shape": "resource", "kind": "clip", "id": ClipId::new(CLIP_RAW).to_tagged()});
    oracle.check(
        &mut gw,
        &caller,
        &wrong_kind_target,
        BindExpected::Err(wrong_kind(ResourceKind::Source, ResourceKind::Clip)),
        "wrong target kind preempts args",
        "target",
        None,
    );
    let mut create_target_wire = add_note_wire(1, bad_args.clone());
    create_target_wire["target"] = create_target();
    oracle.check(
        &mut gw,
        &caller,
        &create_target_wire,
        BindExpected::Err(GatewayError::TargetShapeMismatch {
            expected: "resource",
            actual: "create",
        }),
        "target shape mismatch preempts args",
        "target",
        None,
    );
    let mut no_target = add_note_wire(1, bad_args.clone());
    no_target
        .as_object_mut()
        .expect("wire object")
        .remove("target");
    oracle.check(
        &mut gw,
        &caller,
        &no_target,
        BindExpected::Err(GatewayError::TargetRequired),
        "missing target preempts args",
        "target",
        None,
    );
    let mut unknown_kind_target = add_note_wire(1, bad_args.clone());
    unknown_kind_target["target"] =
        json!({"shape": "resource", "kind": "not-a-kind", "id": source_tagged()});
    oracle.check(
        &mut gw,
        &caller,
        &unknown_kind_target,
        BindExpected::Err(GatewayError::UnknownResourceKind {
            name: "not-a-kind".to_owned(),
        }),
        "unparseable target kind preempts args",
        "target",
        None,
    );
    // Consistency legality precedes args — both directions.
    let mut unconditional_mutation = add_note_wire(1, bad_args.clone());
    unconditional_mutation["consistency"] = unconditional();
    oracle.check(
        &mut gw,
        &caller,
        &unconditional_mutation,
        BindExpected::Err(GatewayError::ConsistencyNotAllowed {
            domain: OperationDomain::ProjectMutation,
            consistency: ConsistencyKind::Unconditional,
        }),
        "unconditional consistency preempts args on mutation",
        "consistency",
        None,
    );
    let mut latest_mutation = add_note_wire(1, bad_args.clone());
    latest_mutation["consistency"] = latest();
    oracle.check(
        &mut gw,
        &caller,
        &latest_mutation,
        BindExpected::Err(GatewayError::ConsistencyNotAllowed {
            domain: OperationDomain::ProjectMutation,
            consistency: ConsistencyKind::Latest,
        }),
        "latest consistency preempts args on mutation",
        "consistency",
        None,
    );
    let mut unconditional_query = source_notes_wire(json!({}), unconditional());
    oracle.check(
        &mut gw,
        &caller,
        &unconditional_query,
        BindExpected::Err(GatewayError::ConsistencyNotAllowed {
            domain: OperationDomain::Query,
            consistency: ConsistencyKind::Unconditional,
        }),
        "unconditional consistency preempts args on query",
        "consistency",
        None,
    );
    // A fixed-snapshot ref that fails SnapshotRef::new is a
    // consistency-stage MalformedRequest before args.
    unconditional_query["consistency"] = json!({"kind": "fixed-snapshot", "snapshot": ""});
    oracle.check(
        &mut gw,
        &caller,
        &unconditional_query,
        BindExpected::Err(GatewayError::MalformedRequest {
            reason: "snapshot ref must be 1..=256 chars".to_owned(),
        }),
        "bad snapshot ref preempts args",
        "consistency",
        None,
    );
    // Control: with every earlier stage valid, bad args reach
    // validation and report the first missing field.
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(1, bad_args.clone()),
        BindExpected::Err(viol("args.key", "missing required field")),
        "empty args object reports first missing field",
        "args",
        Some("add-note-1.1"),
    );

    // Args validation precedes task/grant/idempotency ref
    // construction: bad args + empty task still reports the schema
    // violation, never the MalformedRequest.
    let mut bad_args_bad_task = add_note_wire(1, bad_args.clone());
    bad_args_bad_task["task"] = json!("");
    oracle.check(
        &mut gw,
        &caller,
        &bad_args_bad_task,
        BindExpected::Err(viol("args.key", "missing required field")),
        "args validation preempts task ref",
        "args",
        None,
    );
    let mut bad_args_bad_grant = add_note_wire(1, bad_args.clone());
    bad_args_bad_grant["grant"] = json!("");
    oracle.check(
        &mut gw,
        &caller,
        &bad_args_bad_grant,
        BindExpected::Err(viol("args.key", "missing required field")),
        "args validation preempts grant ref",
        "args",
        None,
    );
    // With valid args the empty refs surface as MalformedRequest.
    let mut good_args_bad_task = add_note_wire(1, add_note_args());
    good_args_bad_task["task"] = json!("");
    oracle.check(
        &mut gw,
        &caller,
        &good_args_bad_task,
        BindExpected::Err(GatewayError::MalformedRequest {
            reason: "task ref must be 1..=256 chars".to_owned(),
        }),
        "empty task ref is malformed after args",
        "refs",
        None,
    );
    let mut good_args_bad_grant = add_note_wire(1, add_note_args());
    good_args_bad_grant["grant"] = json!("");
    oracle.check(
        &mut gw,
        &caller,
        &good_args_bad_grant,
        BindExpected::Err(GatewayError::MalformedRequest {
            reason: "grant ref must be 1..=256 chars".to_owned(),
        }),
        "empty grant ref is malformed after args",
        "refs",
        None,
    );
    let mut good_args_bad_idem = add_note_wire(1, add_note_args());
    good_args_bad_idem["idempotency_key"] = json!("");
    oracle.check(
        &mut gw,
        &caller,
        &good_args_bad_idem,
        BindExpected::Err(GatewayError::MalformedRequest {
            reason: "idempotency key must be 1..=256 chars".to_owned(),
        }),
        "empty idempotency key is malformed after args",
        "refs",
        None,
    );
    // Valid refs pass through verbatim (asserted inside check_ok_fields).
    let mut good_args_refs = add_note_wire(1, add_note_args());
    good_args_refs["task"] = json!("sv659-task-1");
    good_args_refs["grant"] = json!("sv659-grant-1");
    good_args_refs["idempotency_key"] = json!("sv659-idem-1");
    oracle.check(
        &mut gw,
        &caller,
        &good_args_refs,
        BindExpected::Ok,
        "task/grant/idempotency refs pass through",
        "accept",
        Some("add-note-1.1"),
    );

    // ── args presence and top-level shape at bind ──
    for (args, ctx) in [
        (Value::Null, "args-null"),
        (json!(42), "args-number"),
        (json!("x"), "args-string"),
        (json!(true), "args-bool"),
        (json!([]), "args-array"),
    ] {
        oracle.check(
            &mut gw,
            &caller,
            &add_note_wire(1, args),
            BindExpected::Err(viol("args", "expected an object")),
            ctx,
            "args",
            Some("add-note-1.1"),
        );
    }
    let mut no_args_key = add_note_wire(1, add_note_args());
    no_args_key
        .as_object_mut()
        .expect("wire object")
        .remove("args");
    oracle.check(
        &mut gw,
        &caller,
        &no_args_key,
        BindExpected::Err(viol("args", "expected an object")),
        "absent args defaults to null and fails as non-object",
        "args",
        Some("add-note-1.1"),
    );
    // First-missing-field reporting follows sorted schema order:
    // add-note v1.1 fields sort key < off_velocity < position < velocity.
    oracle.check(
        &mut gw,
        &caller,
        &add_note_wire(1, json!({"key": 60})),
        BindExpected::Err(viol("args.position", "missing required field")),
        "partial args reports first missing required field",
        "args",
        Some("add-note-1.1"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &transport_wire(json!({})),
        BindExpected::Err(viol("args.action", "missing required field")),
        "transport empty args",
        "args",
        Some("transport-1.0"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &create_source_wire(json!({})),
        BindExpected::Err(viol("args.division", "missing required field")),
        "create-source empty args",
        "args",
        Some("create-source-1.0"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &source_notes_wire(json!({}), latest()),
        BindExpected::Err(viol("args.range", "missing required field")),
        "source-notes empty args",
        "args",
        Some("source-notes-1.0"),
    );
    oracle.check(
        &mut gw,
        &caller,
        &render_export_wire(json!({})),
        BindExpected::Err(viol("args.format", "missing required field")),
        "render-export empty args",
        "args",
        Some("render-export-1.0"),
    );

    // ── fixture schema semantics through the public bind seam ──
    // add-note v1.1: Integer bounds/types, TimeRange branches, deny.
    let add_note_cases: [ArgsMutation; 17] = [
        (
            |a: &mut Value| a["key"] = json!(-1),
            BindExpected::Err(viol("args.key", "below minimum 0")),
            "key below min",
        ),
        (
            |a: &mut Value| a["key"] = json!(128),
            BindExpected::Err(viol("args.key", "above maximum 127")),
            "key above max",
        ),
        (
            |a: &mut Value| a["key"] = json!(1.5),
            BindExpected::Err(viol("args.key", "expected an integer")),
            "key float rejected",
        ),
        (
            |a: &mut Value| a["key"] = json!("60"),
            BindExpected::Err(viol("args.key", "expected an integer")),
            "key string rejected",
        ),
        (
            |a: &mut Value| a["key"] = json!(true),
            BindExpected::Err(viol("args.key", "expected an integer")),
            "key bool rejected",
        ),
        (
            |a: &mut Value| a["key"] = Value::Null,
            BindExpected::Err(viol("args.key", "expected an integer")),
            "key null rejected",
        ),
        (
            |a: &mut Value| a["velocity"] = json!(0),
            BindExpected::Err(viol("args.velocity", "below minimum 1")),
            "velocity below min",
        ),
        (
            |a: &mut Value| a["velocity"] = json!(128),
            BindExpected::Err(viol("args.velocity", "above maximum 127")),
            "velocity above max",
        ),
        (
            |a: &mut Value| a["position"] = json!({"domain": "media", "start": 240, "len": 480}),
            BindExpected::Err(wrong_domain(TimeDomain::SourceNative, TimeDomain::Media)),
            "position wrong domain",
        ),
        (
            |a: &mut Value| {
                a["position"] = json!({"domain": "source-native", "start": 240, "len": 0});
            },
            BindExpected::Err(viol("args.position.len", "must be positive")),
            "position len zero",
        ),
        (
            |a: &mut Value| a["position"] = json!({"domain": "source-native", "start": 240}),
            BindExpected::Err(viol("args.position.len", "expected an integer")),
            "position len missing",
        ),
        (
            |a: &mut Value| a["position"] = json!({"domain": "bogus", "start": 240, "len": 480}),
            BindExpected::Err(viol("args.position.domain", "unknown time domain: bogus")),
            "position unknown domain tag",
        ),
        (
            |a: &mut Value| a["position"] = json!({"start": 240, "len": 480}),
            BindExpected::Err(viol("args.position.domain", "missing domain tag")),
            "position domain tag missing",
        ),
        (
            |a: &mut Value| {
                a["position"] = json!({
                    "domain": "source-native",
                    "start": 240,
                    "len": 480,
                    "extra": 1,
                });
            },
            BindExpected::Ok,
            "position extra member ignored",
        ),
        (
            |a: &mut Value| a["position"] = json!(42),
            BindExpected::Err(viol(
                "args.position",
                "expected a {domain,start,len} range object",
            )),
            "position non-object",
        ),
        (
            |a: &mut Value| a["position"] = Value::Null,
            BindExpected::Err(viol(
                "args.position",
                "expected a {domain,start,len} range object",
            )),
            "position null is not absence",
        ),
        (
            |a: &mut Value| {
                a.as_object_mut()
                    .expect("args object")
                    .insert("bogus".to_owned(), json!(1));
            },
            BindExpected::Err(viol("args.bogus", "unknown field")),
            "args deny_unknown rejects extra",
        ),
    ];
    for (mutate, expected, ctx) in add_note_cases {
        let mut args = add_note_args();
        mutate(&mut args);
        oracle.check(
            &mut gw,
            &caller,
            &add_note_wire(1, args),
            expected,
            ctx,
            "args",
            Some("add-note-1.1"),
        );
    }

    // transport: Enum members/case, optional TimeRange present-null.
    for (args, expected, ctx) in [
        (
            json!({"action": "stop"}),
            BindExpected::Ok,
            "transport stop",
        ),
        (
            json!({
                "action": "locate",
                "position": {"domain": "project-musical", "start": 0, "len": 1},
            }),
            BindExpected::Ok,
            "transport locate with position",
        ),
        (
            json!({"action": "pause"}),
            BindExpected::Err(viol("args.action", "expected one of play, stop, locate")),
            "transport unknown action",
        ),
        (
            json!({"action": "Play"}),
            BindExpected::Err(viol("args.action", "expected one of play, stop, locate")),
            "transport action case-sensitive",
        ),
        (
            json!({"action": 42}),
            BindExpected::Err(viol("args.action", "expected an enum string")),
            "transport action non-string",
        ),
        (
            json!({
                "action": "play",
                "position": {"domain": "source-native", "start": 0, "len": 1},
            }),
            BindExpected::Err(wrong_domain(
                TimeDomain::ProjectMusical,
                TimeDomain::SourceNative,
            )),
            "transport position wrong domain",
        ),
        (
            json!({
                "action": "play",
                "position": {"domain": "project-musical", "start": 0, "len": 0},
            }),
            BindExpected::Err(viol("args.position.len", "must be positive")),
            "transport position len zero",
        ),
        // Optional *field* present-null is validated against
        // TimeRange and rejected — only ValueSchema::Optional
        // accepts null.
        (
            json!({"action": "play", "position": null}),
            BindExpected::Err(viol(
                "args.position",
                "expected a {domain,start,len} range object",
            )),
            "transport position present-null rejected",
        ),
        (
            json!({
                "action": "play",
                "position": {"domain": "project-musical", "start": -1, "len": 1},
            }),
            BindExpected::Ok,
            "transport negative start accepted",
        ),
        (
            json!({"action": "play", "bogus": 1}),
            BindExpected::Err(viol("args.bogus", "unknown field")),
            "transport deny_unknown",
        ),
    ] {
        oracle.check(
            &mut gw,
            &caller,
            &transport_wire(args),
            expected,
            ctx,
            "args",
            Some("transport-1.0"),
        );
    }

    // create-source / source-notes / render-export spot semantics.
    for (args, expected, ctx) in [
        (
            json!({"division": 1}),
            BindExpected::Ok,
            "division minimum boundary",
        ),
        (
            json!({"division": 0}),
            BindExpected::Err(viol("args.division", "below minimum 1")),
            "division below minimum",
        ),
        (
            json!({"division": -5}),
            BindExpected::Err(viol("args.division", "below minimum 1")),
            "division negative",
        ),
        (
            json!({"division": 1.5}),
            BindExpected::Err(viol("args.division", "expected an integer")),
            "division float rejected",
        ),
    ] {
        oracle.check(
            &mut gw,
            &caller,
            &create_source_wire(args),
            expected,
            ctx,
            "args",
            Some("create-source-1.0"),
        );
    }
    for (args, consistency, expected, ctx) in [
        (
            json!({"range": {"domain": "source-native", "start": 0, "len": 10, "extra": "ignored"}}),
            latest(),
            BindExpected::Ok,
            "source-notes range extra member ignored",
        ),
        (
            json!({"range": {"domain": "media", "start": 0, "len": 10}}),
            latest(),
            BindExpected::Err(wrong_domain(TimeDomain::SourceNative, TimeDomain::Media)),
            "source-notes range wrong domain",
        ),
        (
            json!({"range": {"domain": "source-native", "start": 0, "len": 10}}),
            json!({"kind": "read-at", "revision": 3}),
            BindExpected::Ok,
            "source-notes read-at consistency",
        ),
    ] {
        oracle.check(
            &mut gw,
            &caller,
            &source_notes_wire(args, consistency),
            expected,
            ctx,
            "args",
            Some("source-notes-1.0"),
        );
    }
    for (args, expected, ctx) in [
        (json!({"format": "flac"}), BindExpected::Ok, "flac accepted"),
        (
            json!({"format": "FLAC"}),
            BindExpected::Err(viol("args.format", "expected one of wav, flac")),
            "format case-sensitive",
        ),
        (
            json!({"format": null}),
            BindExpected::Err(viol("args.format", "expected an enum string")),
            "format null rejected",
        ),
    ] {
        oracle.check(
            &mut gw,
            &caller,
            &render_export_wire(args),
            expected,
            ctx,
            "args",
            Some("render-export-1.0"),
        );
    }

    // ── test-local variant matrix through bind ──
    for (args, expected, ctx) in [
        // Bool
        (
            json!({"flag": false, "label": "ok"}),
            BindExpected::Ok,
            "flag false",
        ),
        (
            json!({"flag": 1, "label": "ok"}),
            BindExpected::Err(viol("args.flag", "expected a boolean")),
            "flag int rejected",
        ),
        (
            json!({"flag": "true", "label": "ok"}),
            BindExpected::Err(viol("args.flag", "expected a boolean")),
            "flag string rejected",
        ),
        (
            json!({"flag": null, "label": "ok"}),
            BindExpected::Err(viol("args.flag", "expected a boolean")),
            "flag null rejected",
        ),
        // Number (optional field: absent ok, present-null rejected)
        (
            json!({"flag": true, "label": "ok", "ratio": 1.5}),
            BindExpected::Ok,
            "ratio float accepted",
        ),
        (
            json!({"flag": true, "label": "ok", "ratio": -2}),
            BindExpected::Ok,
            "ratio int accepted",
        ),
        (
            json!({"flag": true, "label": "ok", "ratio": "x"}),
            BindExpected::Err(viol("args.ratio", "expected a number")),
            "ratio string rejected",
        ),
        (
            json!({"flag": true, "label": "ok", "ratio": null}),
            BindExpected::Err(viol("args.ratio", "expected a number")),
            "ratio present-null rejected",
        ),
        // String char-count bound
        (
            json!({"flag": true, "label": "abcd"}),
            BindExpected::Ok,
            "label at max chars",
        ),
        (
            json!({"flag": true, "label": "abcde"}),
            BindExpected::Err(viol("args.label", "longer than 4 chars")),
            "label over max chars",
        ),
        (
            json!({"flag": true, "label": "日本語"}),
            BindExpected::Ok,
            "label multibyte within chars",
        ),
        (
            json!({"flag": true, "label": 42}),
            BindExpected::Err(viol("args.label", "expected a string")),
            "label non-string rejected",
        ),
        // Id — typed errors surface through bind
        (
            json!({"flag": true, "label": "ok", "ref_id": SourceId::new(5).to_tagged()}),
            BindExpected::Ok,
            "ref_id valid source id",
        ),
        (
            json!({"flag": true, "label": "ok", "ref_id": ClipId::new(CLIP_RAW).to_tagged()}),
            BindExpected::Err(wrong_kind(ResourceKind::Source, ResourceKind::Clip)),
            "ref_id wrong kind typed error",
        ),
        (
            json!({"flag": true, "label": "ok", "ref_id": "bogus"}),
            BindExpected::Err(invalid_id("bogus")),
            "ref_id malformed typed error",
        ),
        (
            json!({"flag": true, "label": "ok", "ref_id": 42}),
            BindExpected::Err(viol("args.ref_id", "expected a tagged id string")),
            "ref_id non-string rejected",
        ),
        (
            json!({"flag": true, "label": "ok", "ref_id": null}),
            BindExpected::Err(viol("args.ref_id", "expected a tagged id string")),
            "ref_id present-null rejected",
        ),
        // Array bound + element paths + optional-field null
        (
            json!({"flag": true, "label": "ok", "notes": [1, 2, 3]}),
            BindExpected::Ok,
            "notes at max elements",
        ),
        (
            json!({"flag": true, "label": "ok", "notes": []}),
            BindExpected::Ok,
            "notes empty",
        ),
        (
            json!({"flag": true, "label": "ok", "notes": [1, 2, 3, 4]}),
            BindExpected::Err(viol("args.notes", "more than 3 elements")),
            "notes over max elements",
        ),
        (
            json!({"flag": true, "label": "ok", "notes": [1, "x"]}),
            BindExpected::Err(viol("args.notes[1]", "expected an integer")),
            "notes element path",
        ),
        (
            json!({"flag": true, "label": "ok", "notes": "x"}),
            BindExpected::Err(viol("args.notes", "expected an array")),
            "notes non-array rejected",
        ),
        (
            json!({"flag": true, "label": "ok", "notes": null}),
            BindExpected::Err(viol("args.notes", "expected an array")),
            "notes present-null rejected",
        ),
        // Optional(Integer) — the only null-accepting shape
        (
            json!({"flag": true, "label": "ok", "maybe": null}),
            BindExpected::Ok,
            "maybe null accepted",
        ),
        (
            json!({"flag": true, "label": "ok", "maybe": 5}),
            BindExpected::Ok,
            "maybe int accepted",
        ),
        (
            json!({"flag": true, "label": "ok", "maybe": -1}),
            BindExpected::Err(viol("args.maybe", "below minimum 0")),
            "maybe below min",
        ),
        (
            json!({"flag": true, "label": "ok", "maybe": "x"}),
            BindExpected::Err(viol("args.maybe", "expected an integer")),
            "maybe string rejected",
        ),
        // Nested closed object
        (
            json!({"flag": true, "label": "ok", "inner": {"n": 2}}),
            BindExpected::Ok,
            "inner valid",
        ),
        (
            json!({"flag": true, "label": "ok", "inner": null}),
            BindExpected::Err(viol("args.inner", "expected an object")),
            "inner present-null rejected",
        ),
        (
            json!({"flag": true, "label": "ok", "inner": {}}),
            BindExpected::Err(viol("args.inner.n", "missing required field")),
            "inner missing field",
        ),
        (
            json!({"flag": true, "label": "ok", "inner": {"n": 0}}),
            BindExpected::Err(viol("args.inner.n", "below minimum 1")),
            "inner below min",
        ),
        (
            json!({"flag": true, "label": "ok", "inner": {"n": 2, "zz": 1}}),
            BindExpected::Err(viol("args.inner.zz", "unknown field")),
            "inner deny_unknown",
        ),
        // Nested open object — undeclared keys pass
        (
            json!({"flag": true, "label": "ok", "open": {"x": 1, "extra": [1, 2]}}),
            BindExpected::Ok,
            "open object allows extras",
        ),
        (
            json!({"flag": true, "label": "ok", "open": {"x": "bad"}}),
            BindExpected::Err(viol("args.open.x", "expected an integer")),
            "open object field still validated",
        ),
        (
            json!({"flag": true, "label": "ok", "open": null}),
            BindExpected::Err(viol("args.open", "expected an object")),
            "open present-null rejected",
        ),
        // Top-level deny + required-field ordering (flag < label)
        (
            json!({"flag": true, "label": "ok", "bogus": 1}),
            BindExpected::Err(viol("args.bogus", "unknown field")),
            "matrix deny_unknown",
        ),
        (
            json!({}),
            BindExpected::Err(viol("args.flag", "missing required field")),
            "matrix empty args first required",
        ),
        (
            json!({"label": "ok"}),
            BindExpected::Err(viol("args.flag", "missing required field")),
            "matrix missing flag",
        ),
        (
            json!({"flag": true}),
            BindExpected::Err(viol("args.label", "missing required field")),
            "matrix missing label",
        ),
        (
            json!(42),
            BindExpected::Err(viol("args", "expected an object")),
            "matrix non-object args",
        ),
    ] {
        oracle.check(
            &mut gw,
            &caller,
            &matrix_wire(args),
            expected,
            ctx,
            "args",
            Some("test-local-1.0"),
        );
    }

    // Disabled capability control: even valid args cannot bind.
    oracle.check(
        &mut gw,
        &caller,
        &disabled_wire(json!({})),
        BindExpected::Err(GatewayError::Unavailable {
            id: "synvelis.test.disabled".to_owned(),
            availability: Availability::Disabled {
                reason: "slice45 disabled fixture".to_owned(),
            },
        }),
        "disabled capability rejects valid args too",
        "capability",
        Some("cap-disabled"),
    );

    // Dedicated Ok rows pinning domain/target/consistency outcomes —
    // counted oracle rows whose returned request gets the
    // descriptor-field assertions the generic echo check skips.
    let transport_ok = oracle
        .check(
            &mut gw,
            &caller,
            &transport_wire(json!({
                "action": "locate",
                "position": {"domain": "project-musical", "start": 0, "len": 1},
            })),
            BindExpected::Ok,
            "transport domain/target/consistency fields",
            "accept",
            Some("transport-1.0"),
        )
        .expect("transport binds");
    assert_eq!(transport_ok.domain(), OperationDomain::RuntimeControl);
    assert_eq!(transport_ok.target(), &OperationTarget::None);
    assert_eq!(transport_ok.consistency(), &Consistency::Unconditional);

    let add_note_ok = oracle
        .check(
            &mut gw,
            &caller,
            &add_note_wire(0, add_note_args()),
            BindExpected::Ok,
            "add-note domain/consistency/input_schema fields",
            "accept",
            Some("add-note-1.0"),
        )
        .expect("add-note binds");
    assert_eq!(add_note_ok.domain(), OperationDomain::ProjectMutation);
    assert_eq!(
        add_note_ok.consistency(),
        &Consistency::ExpectedRevision {
            revision: synvelis_project::ProjectRevision(10),
        }
    );
    assert_eq!(
        add_note_ok.input_schema(),
        &SchemaRef::new("synvelis.midi.add-note.input", 1, 0),
        "requested 1.0 schema ref is what input_schema reports"
    );

    let notes_ok = oracle
        .check(
            &mut gw,
            &caller,
            &source_notes_wire(
                json!({"range": {"domain": "source-native", "start": 0, "len": 10}}),
                latest(),
            ),
            BindExpected::Ok,
            "source-notes domain/consistency fields",
            "accept",
            Some("source-notes-1.0"),
        )
        .expect("source-notes binds");
    assert_eq!(notes_ok.domain(), OperationDomain::Query);
    assert_eq!(notes_ok.consistency(), &Consistency::Latest);

    // Reachability: every pipeline stage must have produced an outcome,
    // every declared schema-selection case must be observed, and the
    // observed error codes must equal the bind-reachable closed set
    // exactly — `"unlisted"` or a missing code fails the pin.
    assert_eq!(oracle.rows, 130, "bind oracle row count drifted");
    assert_eq!(
        oracle.stages,
        BIND_STAGES.iter().copied().collect::<BTreeSet<_>>()
    );
    assert_eq!(
        oracle.cases,
        BIND_CASES.iter().copied().collect::<BTreeSet<_>>()
    );
    assert_eq!(
        oracle.codes,
        BIND_CODES.iter().copied().collect::<BTreeSet<_>>()
    );
    assert!(oracle.accepts > 0, "accept rows must be reachable");
    assert!(oracle.errors > 0, "error rows must be reachable");
}

// ── slice 46: args depth bounded projection ──
//
// slice 45 pinned `ValueSchema::validate` semantics at bounded
// composition (~3 levels); slice 46 pushes the composition bound
// deeper — the finite projection of the "arbitrary-depth args"
// residual named by slices 44/45. Two sections share one deep schema:
//
// A. `ValueSchema::validate` rows — one atomic action is one
//    `schema.validate("args", &value)` over the deep schema (or the
//    pure-object chain schema). Expectations are exact
//    `Result<(), GatewayError>` values including contractual
//    `path`/`reason` strings at depth.
// B. `Gateway::bind` rows — one atomic action is `parse_wire` +
//    `bind` over a wire `Value` carrying deep args against a
//    test-local `synvelis.test.args-deep` capability registered with
//    the same deep schema.
//
// Boundary: `evidence/sv659/slice46-args-depth-explicit-state-boundary.md`.

/// The slice-46 deep composition schema —
/// `args.env.items[i].opt.deep[j].{flag,leaf}`: closed Object →
/// required Array(max 3) → closed element Object → optional
/// Optional-wrapped OPEN Object → required Array(max 2) → closed
/// leaf Object. Deepest violation path is 7 segments below `args`.
/// Field names are chosen so sorted-order first-error is observable
/// at every level (`items` < `mode`, `n` < `opt`, `flag` < `leaf`).
fn deep_schema() -> ValueSchema {
    ValueSchema::Object {
        fields: BTreeMap::from([(
            "env".to_owned(),
            FieldSchema::required(ValueSchema::Object {
                fields: BTreeMap::from([
                    (
                        "items".to_owned(),
                        FieldSchema::required(ValueSchema::Array {
                            item: Box::new(ValueSchema::Object {
                                fields: BTreeMap::from([
                                    (
                                        "n".to_owned(),
                                        FieldSchema::required(ValueSchema::Integer {
                                            min: Some(1),
                                            max: Some(9),
                                        }),
                                    ),
                                    (
                                        "opt".to_owned(),
                                        FieldSchema::optional(ValueSchema::Optional(Box::new(
                                            ValueSchema::Object {
                                                fields: BTreeMap::from([(
                                                    "deep".to_owned(),
                                                    FieldSchema::required(ValueSchema::Array {
                                                        item: Box::new(ValueSchema::Object {
                                                            fields: BTreeMap::from([
                                                                (
                                                                    "flag".to_owned(),
                                                                    FieldSchema::required(
                                                                        ValueSchema::Bool,
                                                                    ),
                                                                ),
                                                                (
                                                                    "leaf".to_owned(),
                                                                    FieldSchema::required(
                                                                        ValueSchema::String {
                                                                            max_len: Some(2),
                                                                        },
                                                                    ),
                                                                ),
                                                            ]),
                                                            deny_unknown: true,
                                                        }),
                                                        max_len: Some(2),
                                                    }),
                                                )]),
                                                deny_unknown: false,
                                            },
                                        ))),
                                    ),
                                ]),
                                deny_unknown: true,
                            }),
                            max_len: Some(3),
                        }),
                    ),
                    (
                        "mode".to_owned(),
                        FieldSchema::required(ValueSchema::Enum {
                            values: vec!["a".to_owned(), "b".to_owned()],
                        }),
                    ),
                ]),
                deny_unknown: true,
            }),
        )]),
        deny_unknown: true,
    }
}

/// A pure six-edge object chain —
/// `args.a.b.c.d.e.f` — isolating path composition from arrays and
/// optionals.
fn deep_chain_schema() -> ValueSchema {
    ValueSchema::Object {
        fields: BTreeMap::from([(
            "a".to_owned(),
            FieldSchema::required(ValueSchema::Object {
                fields: BTreeMap::from([(
                    "b".to_owned(),
                    FieldSchema::required(ValueSchema::Object {
                        fields: BTreeMap::from([(
                            "c".to_owned(),
                            FieldSchema::required(ValueSchema::Object {
                                fields: BTreeMap::from([(
                                    "d".to_owned(),
                                    FieldSchema::required(ValueSchema::Object {
                                        fields: BTreeMap::from([(
                                            "e".to_owned(),
                                            FieldSchema::required(ValueSchema::Object {
                                                fields: BTreeMap::from([(
                                                    "f".to_owned(),
                                                    FieldSchema::required(ValueSchema::Integer {
                                                        min: Some(0),
                                                        max: None,
                                                    }),
                                                )]),
                                                deny_unknown: true,
                                            }),
                                        )]),
                                        deny_unknown: true,
                                    }),
                                )]),
                                deny_unknown: true,
                            }),
                        )]),
                        deny_unknown: true,
                    }),
                )]),
                deny_unknown: true,
            }),
        )]),
        deny_unknown: true,
    }
}

/// The canonical deep-valid args — three elements covering opt
/// present / absent / explicit-null, an open-object `extra` member
/// carrying a five-level value the schema never declares, and a
/// two-element `deep` array at the maximum bound.
fn deep_valid_args() -> Value {
    json!({
        "env": {
            "items": [
                {"n": 5, "opt": {"deep": [{"flag": true, "leaf": "ok"}, {"flag": false, "leaf": "xy"}], "extra": {"a": {"b": {"c": [1, {"d": null}]}}}}},
                {"n": 1},
                {"n": 9, "opt": null},
            ],
            "mode": "a",
        }
    })
}

fn deep_wire(args: Value) -> Value {
    wire_json(
        "synvelis.test.args-deep",
        0,
        "synvelis.test.args-deep.input",
        1,
        0,
        None,
        args,
        unconditional(),
    )
}

#[allow(clippy::result_large_err)] // mirrors the gateway signature
fn register_deep_capability(gw: &mut Gateway) -> Result<(), ErrorEnvelope> {
    gw.schemas_mut().register(
        "synvelis.test.args-deep.input",
        SchemaVersion::new(1, 0),
        deep_schema(),
    )?;
    gw.schemas_mut().register(
        "synvelis.test.args-deep.output",
        SchemaVersion::new(1, 0),
        ValueSchema::Object {
            fields: BTreeMap::new(),
            deny_unknown: false,
        },
    )?;
    gw.register_capability(
        test_descriptor(
            "synvelis.test.args-deep",
            SchemaRef::new("synvelis.test.args-deep.input", 1, 0),
            Availability::Available,
        ),
        None,
    )?;
    Ok(())
}

/// Deterministic finite explicit-state oracle for the args-depth
/// residual — the deep-composition half of the slice-46 boundary.
///
/// Section A (`validate` rows) pins `ValueSchema::validate` on the
/// 7-segment deep schema and the 6-edge pure chain: accepts at every
/// bound, violations with exact deep `path`/`reason` strings, sorted
/// first-error ordering at each level, `Optional` null short-circuit
/// at depth, `deny_unknown` boundary rejection without descending
/// into undeclared values, and open-object extras of arbitrary
/// content shape passing uninspected. Section B (`bind` rows) pins
/// the same deep args through `Gateway::parse_wire` + `bind`:
/// verbatim echo on accept and the identical violation paths through
/// the public pipeline.
///
/// Excluded: unbounded args depth/shape (this oracle pins depth ≤ 8
/// on the wire side and 7 schema segments here), args business
/// meaning, `invoke`/authorization/executor, serde internals,
/// raw JSON bytes, duplicate keys, allocation failure, and any
/// whole-product guarantee.
#[allow(clippy::too_many_lines)] // exhaustive finite table stays in one oracle for auditability
#[test]
fn args_depth_explicit_state_oracle() {
    let mut validate_oracle = ValidateOracle::default();
    let deep = deep_schema();
    let chain = deep_chain_schema();

    // ── A. validate: accepts ──
    for (value, ctx) in [
        (deep_valid_args(), "deep-valid-full"),
        (
            json!({"env": {"items": [], "mode": "b"}}),
            "deep-valid-minimal",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": null}], "mode": "a"}}),
            "opt-null-at-depth",
        ),
        (
            json!({"env": {"items": [{"n": 1}], "mode": "a"}}),
            "opt-absent-at-depth",
        ),
        (
            json!({"env": {"items": [{"n": 1}, {"n": 2}, {"n": 3}], "mode": "b"}}),
            "items-at-max",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": "ok"}], "extra": {"a": {"b": {"c": {"d": {"e": {"f": {"g": null}}}}}}}}}], "mode": "a"}}),
            "open-extra-seven-deep",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": "あい"}]}}], "mode": "a"}}),
            "leaf-multibyte-at-max",
        ),
    ] {
        validate_oracle.check(&deep, &value, Ok(()), ctx, "compose");
    }
    // The chain schema's own accept row.
    validate_oracle.check(
        &chain,
        &json!({"a": {"b": {"c": {"d": {"e": {"f": 0}}}}}}),
        Ok(()),
        "chain-valid",
        "compose",
    );

    // ── A. validate: violations with exact deep paths ──
    for (value, expected, ctx) in [
        (
            json!(42),
            Err(viol("args", "expected an object")),
            "args-non-object",
        ),
        (
            json!({}),
            Err(viol("args.env", "missing required field")),
            "args-env-missing",
        ),
        (
            json!({"env": null}),
            Err(viol("args.env", "expected an object")),
            "env-present-null",
        ),
        (
            json!({"env": {"items": "x", "mode": "a"}}),
            Err(viol("args.env.items", "expected an array")),
            "items-non-array",
        ),
        (
            json!({"env": {"items": [{"n": 1}, {"n": 2}, {"n": 3}, {"n": 4}], "mode": "a"}}),
            Err(viol("args.env.items", "more than 3 elements")),
            "items-over-max",
        ),
        (
            json!({"env": {"items": [{"n": 1}], "mode": "a", "zz": 1}}),
            Err(viol("args.env.zz", "unknown field")),
            "env-unknown-at-depth1",
        ),
        (
            json!({"env": {"items": [{"n": 1}], "mode": "c"}}),
            Err(viol("args.env.mode", "expected one of a, b")),
            "mode-invalid",
        ),
        (
            json!({"env": {"items": [{"n": 1}], "mode": 5}}),
            Err(viol("args.env.mode", "expected an enum string")),
            "mode-non-string",
        ),
        (
            json!({"env": {"items": [{"n": 1}], "mode": "a"}, "extra": {"a": {"b": {"c": [1]}}}}),
            Err(viol("args.extra", "unknown field")),
            "args-unknown-deep-extra",
        ),
        (
            json!({"env": {"items": [5], "mode": "a"}}),
            Err(viol("args.env.items[0]", "expected an object")),
            "element-non-object",
        ),
        (
            json!({"env": {"items": [{}], "mode": "a"}}),
            Err(viol("args.env.items[0].n", "missing required field")),
            "element-n-missing",
        ),
        (
            json!({"env": {"items": [{"n": 0}], "mode": "a"}}),
            Err(viol("args.env.items[0].n", "below minimum 1")),
            "element-n-below",
        ),
        (
            json!({"env": {"items": [{"n": 10}], "mode": "a"}}),
            Err(viol("args.env.items[0].n", "above maximum 9")),
            "element-n-above",
        ),
        (
            json!({"env": {"items": [{"n": "x"}], "mode": "a"}}),
            Err(viol("args.env.items[0].n", "expected an integer")),
            "element-n-type",
        ),
        (
            json!({"env": {"items": [{"n": 1, "zz": 9}], "mode": "a"}}),
            Err(viol("args.env.items[0].zz", "unknown field")),
            "element-unknown-at-depth3",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": 5}], "mode": "a"}}),
            Err(viol("args.env.items[0].opt", "expected an object")),
            "opt-non-object",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {}}], "mode": "a"}}),
            Err(viol("args.env.items[0].opt.deep", "missing required field")),
            "opt-deep-missing",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": "x"}}], "mode": "a"}}),
            Err(viol("args.env.items[0].opt.deep", "expected an array")),
            "deep-non-array",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": "ok"}, {"flag": true, "leaf": "ok"}, {"flag": true, "leaf": "ok"}]}}], "mode": "a"}}),
            Err(viol("args.env.items[0].opt.deep", "more than 2 elements")),
            "deep-over-max",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [5]}}], "mode": "a"}}),
            Err(viol("args.env.items[0].opt.deep[0]", "expected an object")),
            "deep-item-non-object",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{}]}}], "mode": "a"}}),
            Err(viol(
                "args.env.items[0].opt.deep[0].flag",
                "missing required field",
            )),
            "deep-flag-missing",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": "x", "leaf": "ok"}]}}], "mode": "a"}}),
            Err(viol(
                "args.env.items[0].opt.deep[0].flag",
                "expected a boolean",
            )),
            "deep-flag-type",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": "abc"}]}}], "mode": "a"}}),
            Err(viol(
                "args.env.items[0].opt.deep[0].leaf",
                "longer than 2 chars",
            )),
            "deep-leaf-over-max",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": 5}]}}], "mode": "a"}}),
            Err(viol(
                "args.env.items[0].opt.deep[0].leaf",
                "expected a string",
            )),
            "deep-leaf-type",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": "ok", "zz": 1}]}}], "mode": "a"}}),
            Err(viol("args.env.items[0].opt.deep[0].zz", "unknown field")),
            "deep-unknown-at-depth7",
        ),
        // Schema-blind depth: a leaf-typed position rejects a deep
        // object at the boundary — validate never descends into it.
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": {"a": {"b": {"c": [1, {"d": null}]}}}}]}}], "mode": "a"}}),
            Err(viol(
                "args.env.items[0].opt.deep[0].leaf",
                "expected a string",
            )),
            "deep-leaf-deep-input",
        ),
        // ── first-error ordering at depth ──
        // flag < leaf inside the deep item: the flag violation wins.
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": "x", "leaf": "abc"}]}}], "mode": "a"}}),
            Err(viol(
                "args.env.items[0].opt.deep[0].flag",
                "expected a boolean",
            )),
            "order-flag-before-leaf",
        ),
        // items < mode at env level: the array bound wins over the
        // enum violation.
        (
            json!({"env": {"items": [{"n": 1}, {"n": 2}, {"n": 3}, {"n": 4}], "mode": "c"}}),
            Err(viol("args.env.items", "more than 3 elements")),
            "order-items-before-mode",
        ),
        // n < opt inside an element: the n violation wins over a
        // deep opt violation.
        (
            json!({"env": {"items": [{"n": 0, "opt": {"deep": [{"flag": "x", "leaf": "abc"}]}}], "mode": "a"}}),
            Err(viol("args.env.items[0].n", "below minimum 1")),
            "order-n-before-opt",
        ),
        // Array elements check in index order: element 0 wins.
        (
            json!({"env": {"items": [{"n": 0}, {"n": 0}], "mode": "a"}}),
            Err(viol("args.env.items[0].n", "below minimum 1")),
            "order-element-index",
        ),
        // Declared fields are checked before unknown keys at every
        // level: the mode violation wins over env.zz.
        (
            json!({"env": {"items": [{"n": 1}], "mode": "c", "zz": 1}}),
            Err(viol("args.env.mode", "expected one of a, b")),
            "order-fields-before-unknown",
        ),
        // A missing required field is reported during the field loop,
        // before the unknown-key scan.
        (
            json!({"env": {"mode": "a", "zz": 1}}),
            Err(viol("args.env.items", "missing required field")),
            "order-missing-before-unknown",
        ),
    ] {
        validate_oracle.check(&deep, &value, expected, ctx, "compose");
    }
    // The chain rows validate against `chain`, not `deep`.
    for (value, expected, ctx) in [
        (
            json!({"a": {"b": {"c": {"d": {"e": {"f": -1}}}}}}),
            Err(viol("args.a.b.c.d.e.f", "below minimum 0")),
            "chain-leaf-violation",
        ),
        (
            json!({"a": {"b": {"c": {"d": {"e": {}}}}}}),
            Err(viol("args.a.b.c.d.e.f", "missing required field")),
            "chain-missing-leaf",
        ),
        (
            json!({"a": {"b": {"c": {"d": {"e": {"f": 1, "zz": 2}}}}}}),
            Err(viol("args.a.b.c.d.e.zz", "unknown field")),
            "chain-unknown-at-depth6",
        ),
        (
            json!({"a": {"b": {"c": {"d": {"e": 5}}}}}),
            Err(viol("args.a.b.c.d.e", "expected an object")),
            "chain-non-object-at-depth5",
        ),
        (
            json!({"a": 5}),
            Err(viol("args.a", "expected an object")),
            "chain-non-object-at-depth1",
        ),
    ] {
        validate_oracle.check(&chain, &value, expected, ctx, "compose");
    }

    // ── B. bind: deep args through the public pipeline ──
    let mut bind_oracle = BindOracle::default();
    let mut gw = fixture_gateway();
    register_deep_capability(&mut gw).expect("deep capability registration");
    let caller = agent_caller();

    for (args, expected, ctx) in [
        (deep_valid_args(), BindExpected::Ok, "bind-deep-valid"),
        (
            json!({"env": {"items": [], "mode": "b"}}),
            BindExpected::Ok,
            "bind-deep-minimal",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": null}], "mode": "a"}}),
            BindExpected::Ok,
            "bind-opt-null",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": {"a": {"b": {"c": [1]}}}}], "extra": {"x": {"y": {"z": [true, null]}}}}}], "mode": "a"}}),
            BindExpected::Err(viol(
                "args.env.items[0].opt.deep[0].leaf",
                "expected a string",
            )),
            "bind-deep-leaf-deep-input",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": "abc"}]}}], "mode": "a"}}),
            BindExpected::Err(viol(
                "args.env.items[0].opt.deep[0].leaf",
                "longer than 2 chars",
            )),
            "bind-deep-leaf-over-max",
        ),
        (
            json!({"env": {"items": [{"n": 1}], "mode": "c"}}),
            BindExpected::Err(viol("args.env.mode", "expected one of a, b")),
            "bind-mode-invalid",
        ),
        (
            json!({"env": {"items": [{"n": 1, "opt": {"deep": [{"flag": true, "leaf": "ok", "zz": 1}]}}], "mode": "a"}}),
            BindExpected::Err(viol("args.env.items[0].opt.deep[0].zz", "unknown field")),
            "bind-deep-unknown",
        ),
        (
            json!({"env": {"items": [{"n": 1}], "mode": "a"}, "extra": {"a": {"b": {"c": [1, {"d": null}]}}}}),
            BindExpected::Err(viol("args.extra", "unknown field")),
            "bind-args-unknown-deep-extra",
        ),
        (
            json!({"items": [{"n": 1}], "mode": "a"}),
            BindExpected::Err(viol("args.env", "missing required field")),
            "bind-env-missing",
        ),
        (
            json!(42),
            BindExpected::Err(viol("args", "expected an object")),
            "bind-args-non-object",
        ),
        (
            Value::Null,
            BindExpected::Err(viol("args", "expected an object")),
            "bind-args-null",
        ),
    ] {
        let stage = match expected {
            BindExpected::Ok => "accept",
            BindExpected::Err(_) => "args",
        };
        bind_oracle.check(
            &mut gw,
            &caller,
            &deep_wire(args),
            expected,
            ctx,
            stage,
            Some("args-deep-1.0"),
        );
    }

    // Reachability: row counts are pinned, every validate row ran the
    // closed error set (any other variant panics inside `check`), and
    // the bind section produced both accepts and errors.
    assert_eq!(
        validate_oracle.rows, 45,
        "deep validate oracle row count drifted"
    );
    assert_eq!(
        validate_oracle.composition_rows, 45,
        "deep rows are all composition"
    );
    assert!(
        validate_oracle.accepts > 0,
        "deep accepts must be reachable"
    );
    assert!(
        validate_oracle.violations > 0,
        "deep violations must be reachable"
    );
    assert_eq!(bind_oracle.rows, 11, "deep bind oracle row count drifted");
    assert!(
        bind_oracle.accepts > 0,
        "deep bind accepts must be reachable"
    );
    assert!(bind_oracle.errors > 0, "deep bind errors must be reachable");
}

#[cfg(kani)]
mod proofs {
    use synvelis_gateway::request::{Consistency, ConsistencyKind};
    use synvelis_gateway::schema::SchemaRef;
    use synvelis_gateway::{OperationDomain, SnapshotRef};
    use synvelis_project::ProjectRevision;

    /// Bounded exhaustive check of the bind pipeline's schema-compat
    /// stage: a requested `SchemaRef` against a declared one over a
    /// small symbolic name/version domain, compared against the
    /// contract restated independently.
    #[kani::proof]
    #[kani::unwind(64)]
    fn schema_ref_compatibility_bounded() {
        let same_name = kani::any::<bool>();
        let requested = SchemaRef::new(
            if same_name {
                "synvelis.test.input"
            } else {
                "synvelis.test.other"
            },
            kani::any::<u32>() & 3,
            kani::any::<u32>() & 3,
        );
        let declared = SchemaRef::new(
            "synvelis.test.input",
            kani::any::<u32>() & 3,
            kani::any::<u32>() & 3,
        );

        let actual = requested.is_compatible_with(&declared);
        let expected = requested.name == declared.name
            && requested.version.major == declared.version.major
            && requested.version.minor <= declared.version.minor;
        assert_eq!(actual, expected);

        kani::cover!(actual, "schema refs compatible");
        kani::cover!(
            !actual
                && requested.name == declared.name
                && requested.version.major == declared.version.major,
            "same name and major but requested minor too new"
        );
        kani::cover!(
            !actual
                && requested.name == declared.name
                && requested.version.major != declared.version.major,
            "same name but major mismatch"
        );
        kani::cover!(
            !actual && requested.name != declared.name,
            "schema name mismatch"
        );
    }

    /// Bounded exhaustive check of the consistency × domain legality
    /// table `Gateway::bind` consults before args validation: all five
    /// consistency variants against all five operation domains,
    /// compared against an independently restated table.
    #[kani::proof]
    #[kani::unwind(16)]
    fn consistency_domain_legality_bounded() {
        let consistencies = [
            Consistency::Latest,
            Consistency::ReadAt {
                revision: ProjectRevision(7),
            },
            Consistency::FixedSnapshot {
                snapshot: SnapshotRef::new("snap-bounded").expect("snapshot ref literal"),
            },
            Consistency::ExpectedRevision {
                revision: ProjectRevision(9),
            },
            Consistency::Unconditional,
        ];
        let domains = [
            OperationDomain::Query,
            OperationDomain::Proposal,
            OperationDomain::ProjectMutation,
            OperationDomain::RuntimeControl,
            OperationDomain::AsyncOperation,
        ];

        for consistency in &consistencies {
            for domain in domains {
                let expected = match (consistency.kind(), domain) {
                    (
                        ConsistencyKind::Latest
                        | ConsistencyKind::ReadAt
                        | ConsistencyKind::FixedSnapshot,
                        OperationDomain::Query | OperationDomain::Proposal,
                    ) => true,
                    (
                        ConsistencyKind::ExpectedRevision,
                        OperationDomain::Proposal | OperationDomain::ProjectMutation,
                    ) => true,
                    (
                        ConsistencyKind::Unconditional,
                        OperationDomain::RuntimeControl | OperationDomain::AsyncOperation,
                    ) => true,
                    _ => false,
                };
                assert_eq!(consistency.allowed_in(domain), expected);
            }
        }

        kani::cover!(
            Consistency::Latest.allowed_in(OperationDomain::Query),
            "query accepts latest"
        );
        kani::cover!(
            Consistency::ExpectedRevision {
                revision: ProjectRevision(1),
            }
            .allowed_in(OperationDomain::ProjectMutation),
            "mutation accepts expected-revision"
        );
        kani::cover!(
            Consistency::Unconditional.allowed_in(OperationDomain::RuntimeControl),
            "runtime control accepts unconditional"
        );
        kani::cover!(
            !Consistency::Latest.allowed_in(OperationDomain::ProjectMutation),
            "latest denied for mutation"
        );
    }
}
