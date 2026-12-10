//! Issue #601 slice 2 — `WireRequest::parse` property suite.
//!
//! Target contracts (product source of truth:
//! `crates/synvelis-gateway/src/wire.rs`):
//!
//! - Parse never panics on arbitrary `serde_json::Value`.
//! - Errors stay in the closed three-way set:
//!   `MalformedRequest` / `SelfDeclaredAuthority` /
//!   `ImplicitTargetRejected` (compile-time exhaustive match).
//! - Every documented authority-shaped top-level key is rejected as
//!   `SelfDeclaredAuthority` echoing the injected field; every
//!   documented implicit-target key as `ImplicitTargetRejected`;
//!   authority wins when both are present (scan order). Injections
//!   come from test-local literal copies of the documented field
//!   lists, not the product constants — an entry deleted from
//!   `FORBIDDEN_AUTHORITY_FIELDS` must still fail (deleting the key
//!   from the product list does not shrink the contract).
//! - The forbidden-key contract is top-level only: the same keys
//!   nested under `args` (not scanned) must not produce those errors.
//! - Accepted input satisfies the wire allow-list structure — a
//!   test-local independent model checker asserts the product contract
//!   rather than re-deriving it from product internals.
//! - Unknown keys inside `capability` / `capability.version` /
//!   `schema` / `schema.version` / `target` (known shape) /
//!   `consistency` (known kind) are `MalformedRequest` — never silently
//!   accepted through the internally tagged enums (serde#2123).
//!
//! Bounds: JSON depth ≤ 4, ≤ 8 children per container, strings ≤ 24
//! chars; the "valid base" generator emits structurally conforming
//! requests so accept-side structure is exercised, not just rejects.

use std::collections::BTreeSet;

use proptest::prelude::*;
use serde_json::{Map, Value, json};
use synvelis_gateway::outcome::GatewayError;
use synvelis_gateway::wire::{
    FORBIDDEN_AUTHORITY_FIELDS, FORBIDDEN_IMPLICIT_TARGET_FIELDS, WireRequest,
};

use crate::strategies::arb_ref_text;

/// The documented authority-field contract — a literal copy of
/// `FORBIDDEN_AUTHORITY_FIELDS` so an entry deleted from the product
/// list is still injected (and still must be rejected). The product
/// constant itself is imported only for a same-content cross-check.
const AUTHORITY_FIELDS: &[&str] = &[
    "principal",
    "caller",
    "authority",
    "auth",
    "authenticated",
    "token",
    "permissions",
    "permission",
    "approved",
    "approval",
    "impersonate",
    "as_user",
    "role",
];

/// Same contract for `FORBIDDEN_IMPLICIT_TARGET_FIELDS`.
const IMPLICIT_TARGET_FIELDS: &[&str] = &[
    "selection",
    "focus",
    "active_window",
    "foreground_window",
    "current_selection",
];

// ---- independent model checker ----
//
// Re-implements the documented accept-side structure contract: parse
// may only accept values that satisfy this predicate. Divergence is
// evidence for the contract review, verified by the mutation run.

/// Struct-level fields serde accepts at the top level.
const TOP_LEVEL_KEYS: &[&str] = &[
    "request_id",
    "capability",
    "schema",
    "project",
    "target",
    "args",
    "consistency",
    "task",
    "grant",
    "idempotency_key",
];

/// Fields with no `#[serde(default)]` — must be present to parse.
const REQUIRED_KEYS: &[&str] = &[
    "request_id",
    "capability",
    "schema",
    "project",
    "consistency",
];

fn object_keys_within(obj: &Map<String, Value>, allowed: &[&str]) -> bool {
    obj.keys().all(|k| allowed.contains(&k.as_str()))
}

/// Mirrors `allowed_target_keys` / `allowed_consistency_keys` plus the
/// required fields serde enforces per variant.
fn nested_tag_object_allows(obj: &Map<String, Value>, tag_key: &str) -> bool {
    let Some(tag) = obj.get(tag_key).and_then(Value::as_str) else {
        return false;
    };
    let (allowed, required): (&[&str], &[&str]) = match (tag_key, tag) {
        ("shape", "resource") => (&["shape", "kind", "id"], &["kind", "id"]),
        ("shape", "resource-set") => (&["shape", "kind", "ids"], &["kind", "ids"]),
        ("shape", "create") => (
            &["shape", "parent_kind", "parent", "creates"],
            &["parent_kind", "parent", "creates"],
        ),
        ("kind", "latest" | "unconditional") => (&["kind"], &[]),
        ("kind", "read-at" | "expected-revision") => (&["kind", "revision"], &["revision"]),
        ("kind", "fixed-snapshot") => (&["kind", "snapshot"], &["snapshot"]),
        _ => return false,
    };
    object_keys_within(obj, allowed) && required.iter().all(|k| obj.contains_key(*k))
}

/// `true` iff `value` satisfies the wire allow-list structure —
/// every input `WireRequest::parse` may legitimately accept.
fn model_allows(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    if !object_keys_within(obj, TOP_LEVEL_KEYS)
        || !REQUIRED_KEYS.iter().all(|k| obj.contains_key(*k))
    {
        return false;
    }
    for name in ["capability", "schema"] {
        let Some(sub) = obj.get(name).and_then(Value::as_object) else {
            return false;
        };
        let version_key: &[&str] = if name == "capability" {
            &["id", "version"]
        } else {
            &["name", "version"]
        };
        if !object_keys_within(sub, version_key) {
            return false;
        }
        if let Some(version) = sub.get("version") {
            let Some(version) = version.as_object() else {
                return false;
            };
            if !object_keys_within(version, &["major", "minor"]) {
                return false;
            }
        }
    }
    // `target` is `Option<WireTarget>`: serde maps an explicit JSON
    // null to `None`, the same as an absent key, so the model treats
    // null as absent rather than as a present non-object.
    if let Some(target) = obj.get("target").filter(|v| !v.is_null()) {
        let Some(target) = target.as_object() else {
            return false;
        };
        if !nested_tag_object_allows(target, "shape") {
            return false;
        }
    }
    if let Some(consistency) = obj.get("consistency") {
        let Some(consistency) = consistency.as_object() else {
            return false;
        };
        if !nested_tag_object_allows(consistency, "kind") {
            return false;
        }
    }
    true
}

// ---- strategies ----

/// JSON object keys: mostly ordinary identifiers, with occasional
/// forbidden-looking keys so arbitrary inputs also reach the scans.
fn arb_json_key() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => "[a-z_]{1,12}",
        1 => prop::sample::select(AUTHORITY_FIELDS.to_vec()).prop_map(str::to_owned),
        1 => prop::sample::select(IMPLICIT_TARGET_FIELDS.to_vec()).prop_map(str::to_owned),
    ]
}

/// Arbitrary JSON values, depth/size-bounded for lane speed.
fn arb_json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|i| json!(i)),
        any::<f64>()
            .prop_filter("finite", |f| f.is_finite())
            .prop_map(|f| json!(f)),
        "[ -~]{0,24}".prop_map(Value::String),
    ];
    leaf.prop_recursive(4, 48, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..8).prop_map(Value::Array),
            prop::collection::btree_map(arb_json_key(), inner, 0..8)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

/// A structurally valid `consistency` object.
fn arb_consistency() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(json!({"kind": "latest"})),
        Just(json!({"kind": "unconditional"})),
        any::<u64>().prop_map(|rev| json!({"kind": "read-at", "revision": rev})),
        any::<u64>().prop_map(|rev| json!({"kind": "expected-revision", "revision": rev})),
        "[ -~]{1,24}".prop_map(|snap| json!({"kind": "fixed-snapshot", "snapshot": snap})),
    ]
}

/// A structurally valid `target` object (or absent).
fn arb_target() -> impl Strategy<Value = Option<Value>> {
    prop::option::of(prop_oneof![
        ("[a-z]{1,12}", "[ -~]{1,32}")
            .prop_map(|(kind, id)| json!({"shape": "resource", "kind": kind, "id": id})),
        ("[a-z]{1,12}", prop::collection::vec("[ -~]{1,16}", 1..4))
            .prop_map(|(kind, ids)| json!({"shape": "resource-set", "kind": kind, "ids": ids})),
        ("[a-z]{1,12}", "[ -~]{1,32}", "[a-z]{1,12}").prop_map(|(pk, parent, creates)| {
            json!({"shape": "create", "parent_kind": pk, "parent": parent, "creates": creates})
        }),
    ])
}

/// A near-valid wire request: structurally conforming, so parse
/// reaches serde and accepts unless a generated value violates a
/// string-ref rule. `args`/`task`/`grant`/`idempotency_key`/`target`
/// stay optional-arbitrary.
fn arb_wire_request() -> impl Strategy<Value = Value> {
    (
        "[a-zA-Z0-9_-]{1,64}",
        arb_ref_text(),
        (any::<u32>(), any::<u32>()),
        arb_ref_text(),
        (any::<u32>(), any::<u32>()),
        "[ -~]{0,32}",
        arb_consistency(),
        arb_target(),
        prop::option::of(arb_ref_text()),
        prop::option::of(arb_ref_text()),
        prop::option::of(arb_ref_text()),
    )
        .prop_map(
            |(
                request_id,
                cap_id,
                (cap_major, cap_minor),
                schema_name,
                (schema_major, schema_minor),
                project,
                consistency,
                target,
                task,
                grant,
                idempotency_key,
            )| {
                let mut req = json!({
                    "request_id": request_id,
                    "capability": {"id": cap_id, "version": {"major": cap_major, "minor": cap_minor}},
                    "schema": {"name": schema_name, "version": {"major": schema_major, "minor": schema_minor}},
                    "project": project,
                    "consistency": consistency,
                });
                let obj = req.as_object_mut().expect("request is an object");
                if let Some(target) = target {
                    obj.insert("target".into(), target);
                }
                if let Some(task) = task {
                    obj.insert("task".into(), Value::String(task));
                }
                if let Some(grant) = grant {
                    obj.insert("grant".into(), Value::String(grant));
                }
                if let Some(key) = idempotency_key {
                    obj.insert("idempotency_key".into(), Value::String(key));
                }
                req
            },
        )
}

/// Insert `key: value` into the top-level object of `req`.
fn inject_top_level(req: &Value, key: &str, value: Value) -> Value {
    let mut req = req.clone();
    req.as_object_mut()
        .expect("wire request is an object")
        .insert(key.into(), value);
    req
}

fn is_malformed(result: &Result<WireRequest, GatewayError>) -> bool {
    matches!(result, Err(GatewayError::MalformedRequest { .. }))
}

/// The closed three-way error contract — a helper so proptest
/// assertions carry no struct-pattern braces.
fn is_contract_error(err: &GatewayError) -> bool {
    matches!(
        err,
        GatewayError::MalformedRequest { .. }
            | GatewayError::SelfDeclaredAuthority { .. }
            | GatewayError::ImplicitTargetRejected { .. }
    )
}

/// Either forbidden-key rejection — the contract is top-level only.
fn is_forbidden_rejection(result: &Result<WireRequest, GatewayError>) -> bool {
    matches!(
        result,
        Err(GatewayError::SelfDeclaredAuthority { .. }
            | GatewayError::ImplicitTargetRejected { .. })
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The documented forbidden lists stay inside the product
    /// constants — an entry deleted from `FORBIDDEN_*` is caught
    /// directly (product may extend, never drop).
    #[test]
    fn documented_forbidden_lists_stay_in_product(_dummy in Just(())) {
        for field in AUTHORITY_FIELDS {
            prop_assert!(FORBIDDEN_AUTHORITY_FIELDS.contains(field));
        }
        for field in IMPLICIT_TARGET_FIELDS {
            prop_assert!(FORBIDDEN_IMPLICIT_TARGET_FIELDS.contains(field));
        }
    }

    /// Any JSON value: parse never panics (proptest catches), and a
    /// rejection stays in the closed three-way error set.
    #[test]
    fn parse_never_panics_and_errors_are_closed(value in arb_json_value()) {
        match WireRequest::parse(&value) {
            Ok(_) => {}
            Err(err) => prop_assert!(
                is_contract_error(&err),
                "error outside the closed set: {:?}",
                err
            ),
        }
    }

    /// Accept side: parse may only accept values satisfying the
    /// independent allow-list model; reject side stays closed.
    #[test]
    fn accepted_values_satisfy_allowlist_model(req in arb_wire_request()) {
        match WireRequest::parse(&req) {
            Ok(_) => prop_assert!(
                model_allows(&req),
                "parse accepted a structure outside the allow-list model: {req}"
            ),
            Err(err) => prop_assert!(
                matches!(err, GatewayError::MalformedRequest { .. }),
                "unexpected error variant on forbidden-free input: {err:?}"
            ),
        }
    }

    /// Every authority-shaped top-level key is rejected as
    /// `SelfDeclaredAuthority` echoing the injected field.
    #[test]
    fn authority_fields_rejected(
        req in arb_wire_request(),
        field in prop::sample::select(AUTHORITY_FIELDS.to_vec()),
        injected in arb_json_value(),
    ) {
        let req = inject_top_level(&req, field, injected);
        match WireRequest::parse(&req) {
            Err(GatewayError::SelfDeclaredAuthority { field: f }) => {
                prop_assert_eq!(f, field);
            }
            other => prop_assert!(false, "expected SelfDeclaredAuthority, got {:?}", other),
        }
    }

    /// Every implicit-target top-level key is rejected as
    /// `ImplicitTargetRejected` echoing the injected field.
    #[test]
    fn implicit_target_fields_rejected(
        req in arb_wire_request(),
        field in prop::sample::select(IMPLICIT_TARGET_FIELDS.to_vec()),
        injected in arb_json_value(),
    ) {
        let req = inject_top_level(&req, field, injected);
        match WireRequest::parse(&req) {
            Err(GatewayError::ImplicitTargetRejected { field: f }) => {
                prop_assert_eq!(f, field);
            }
            other => prop_assert!(false, "expected ImplicitTargetRejected, got {:?}", other),
        }
    }

    /// The authority scan precedes the implicit-target scan: both
    /// present → `SelfDeclaredAuthority`.
    #[test]
    fn authority_precedes_implicit_target(
        req in arb_wire_request(),
        auth in prop::sample::select(AUTHORITY_FIELDS.to_vec()),
        implicit in prop::sample::select(IMPLICIT_TARGET_FIELDS.to_vec()),
        auth_value in arb_json_value(),
        implicit_value in arb_json_value(),
    ) {
        let req = inject_top_level(&req, auth, auth_value);
        let req = inject_top_level(&req, implicit, implicit_value);
        match WireRequest::parse(&req) {
            Err(GatewayError::SelfDeclaredAuthority { field }) => prop_assert_eq!(field, auth),
            other => prop_assert!(false, "expected SelfDeclaredAuthority, got {:?}", other),
        }
    }

    /// 同名キーが `args` の中だけにある有効なリクエストは受理し、値を保持する。
    #[test]
    fn valid_request_with_forbidden_keys_in_args_is_accepted(value in arb_json_value()) {
        let args = json!({"principal": value, "selection": false});
        let req = json!({
            "request_id": "request-1",
            "capability": {"id": "transport.play", "version": {"major": 1, "minor": 0}},
            "schema": {"name": "transport.play", "version": {"major": 1, "minor": 0}},
            "project": "project-00000000000000000000000000000001",
            "consistency": {"kind": "latest"},
            "args": args,
        });
        prop_assert_eq!(WireRequest::parse(&req)?.args, args);
    }

    /// Top-level-only contract: the same keys nested under `args`
    /// (a non-scanned field) must not produce the rejections.
    #[test]
    fn forbidden_keys_nested_under_args_not_rejected(
        req in arb_wire_request(),
        field in prop::sample::select(
            AUTHORITY_FIELDS
                .iter()
                .chain(IMPLICIT_TARGET_FIELDS)
                .copied()
                .collect::<Vec<_>>(),
        ),
        nested in arb_json_value(),
    ) {
        let mut req = req;
        req.as_object_mut()
            .expect("wire request is an object")
            .insert("args".into(), json!({field: nested}));
        let result = WireRequest::parse(&req);
        prop_assert!(!is_forbidden_rejection(&result));
    }

    /// Unknown keys inside the owned nested objects are
    /// `MalformedRequest` — never silently accepted.
    #[test]
    fn unknown_nested_keys_are_malformed(
        req in arb_wire_request(),
        site in prop::sample::select(vec![
            "capability",
            "capability.version",
            "schema",
            "schema.version",
        ]),
    ) {
        let mut req = req;
        let path: Vec<&str> = site.split('.').collect();
        let mut cursor = req.as_object_mut().expect("request is an object");
        for key in &path[..path.len() - 1] {
            cursor = cursor
                .get_mut(*key)
                .and_then(Value::as_object_mut)
                .expect("nested container is an object");
        }
        cursor
            .get_mut(path[path.len() - 1])
            .and_then(Value::as_object_mut)
            .expect("nested container is an object")
            .insert("zz-extra".into(), Value::Null);
        prop_assert!(is_malformed(&WireRequest::parse(&req)));
    }

    /// Dropping any required key → `MalformedRequest`.
    #[test]
    fn missing_required_keys_are_malformed(
        req in arb_wire_request(),
        key in prop::sample::select(REQUIRED_KEYS.to_vec()),
    ) {
        let mut req = req;
        req.as_object_mut()
            .expect("wire request is an object")
            .remove(key);
        prop_assert!(is_malformed(&WireRequest::parse(&req)));
    }
}

// ── slice 43 GW-P02/GW-P03/GW-P08 deterministic explicit-state oracle ──
//
// One atomic action is one complete `WireRequest::parse` over one
// immutable `serde_json::Value`; GW-P03 adds one `model_allows`
// check on accepts. The finite state and exclusions are documented
// in `evidence/sv659/slice43-wire-parse-explicit-state-boundary.md`.

/// Handwritten expectation for one oracle row — the closed outcome
/// `WireRequest::parse` must produce. `Malformed` covers every
/// `MalformedRequest` regardless of `reason` text: serde diagnostics
/// are not contractual.
#[derive(Clone, Copy, Debug)]
enum Expected {
    Ok,
    Malformed,
    Authority(&'static str),
    ImplicitTarget(&'static str),
}

/// Normalized actual outcome. An `Err` variant outside the contract
/// three is a GW-P02 failure raised before comparison.
#[derive(Debug)]
enum Actual<'a> {
    Ok,
    Malformed,
    Authority(&'a str),
    ImplicitTarget(&'a str),
}

/// Reachability accounting — every outcome class and every GW-P08
/// nested position must be observed at least once.
#[derive(Default)]
struct WireOracle {
    rows: usize,
    accepts: usize,
    malformed: usize,
    authority_rejects: usize,
    implicit_rejects: usize,
    model_checked: usize,
    nested_unknown_sites: BTreeSet<&'static str>,
    position_sites: BTreeSet<&'static str>,
}

impl WireOracle {
    fn check_inner(
        &mut self,
        value: &Value,
        expected: Expected,
        ctx: &str,
        site: Option<&'static str>,
    ) {
        self.rows += 1;
        if let Some(site) = site {
            self.nested_unknown_sites.insert(site);
        }
        let result = WireRequest::parse(value);
        let actual = match &result {
            Ok(_) => Actual::Ok,
            Err(GatewayError::MalformedRequest { .. }) => Actual::Malformed,
            Err(GatewayError::SelfDeclaredAuthority { field }) => Actual::Authority(field.as_str()),
            Err(GatewayError::ImplicitTargetRejected { field }) => {
                Actual::ImplicitTarget(field.as_str())
            }
            Err(other) => panic!("GW-P02 closed-set violation at {ctx}: {other:?}"),
        };
        if matches!(actual, Actual::Ok) {
            assert!(
                model_allows(value),
                "GW-P03 allow-list violation at {ctx}: accepted {value}"
            );
            self.model_checked += 1;
        }
        let matched = match (&expected, &actual) {
            (Expected::Ok, Actual::Ok) => {
                self.accepts += 1;
                true
            }
            (Expected::Malformed, Actual::Malformed) => {
                self.malformed += 1;
                true
            }
            (Expected::Authority(field), Actual::Authority(actual)) => {
                assert_eq!(*field, *actual, "authority field echo drifted at {ctx}");
                self.authority_rejects += 1;
                true
            }
            (Expected::ImplicitTarget(field), Actual::ImplicitTarget(actual)) => {
                assert_eq!(
                    *field, *actual,
                    "implicit-target field echo drifted at {ctx}"
                );
                self.implicit_rejects += 1;
                true
            }
            _ => false,
        };
        assert!(
            matched,
            "explicit-state oracle mismatch at {ctx}: expected {expected:?}, got {actual:?} for input {value}"
        );
    }

    /// One row with an explicit expectation.
    fn check(&mut self, value: &Value, expected: Expected, ctx: &str) {
        self.check_inner(value, expected, ctx, None);
    }

    /// GW-P08 row: `value` must be `MalformedRequest`, and `site`
    /// records the nested position for reachability.
    fn check_site(&mut self, value: &Value, site: &'static str) {
        self.check_inner(value, Expected::Malformed, site, Some(site));
    }

    /// Forbidden-key position row: `value` must produce `expected`,
    /// and `site` records the contract-key position for reachability.
    fn check_position(&mut self, value: &Value, expected: Expected, ctx: &str, site: &'static str) {
        self.position_sites.insert(site);
        self.check_inner(value, expected, ctx, None);
    }
}

/// The canonical conforming request — every documented top-level
/// position populated, no forbidden keys, nested objects in
/// known-tag valid form.
fn oracle_valid_base() -> Value {
    json!({
        "request_id": "req-oracle-1",
        "capability": {"id": "synvelis.transport.set-position", "version": {"major": 1, "minor": 0}},
        "schema": {"name": "synvelis.transport.set-position.input", "version": {"major": 1, "minor": 0}},
        "project": "project-00000000000000000000000000000001",
        "target": {"shape": "resource", "kind": "source", "id": "source-0000000000000000000000000000000a"},
        "args": {"position": 0},
        "consistency": {"kind": "latest"},
        "task": "task-oracle",
        "grant": "grant-oracle",
        "idempotency_key": "idem-oracle",
    })
}

/// Same request minus the required `project` key — a serde-doomed
/// base proving the forbidden-key scan precedes serde validation.
fn oracle_invalid_base() -> Value {
    let mut base = oracle_valid_base();
    base.as_object_mut()
        .expect("base is an object")
        .remove("project");
    base
}

/// `base` with `key: val` set at `path` — the last element names the
/// key to insert or replace; every earlier step must be an object.
fn oracle_set_at(base: &Value, path: &[&str], val: Value) -> Value {
    oracle_insert_at(base, &path[..path.len() - 1], path[path.len() - 1], val)
}

/// `base` with `key: val` inserted into the object at `path` — an
/// empty `path` addresses the top-level object.
fn oracle_insert_at(base: &Value, path: &[&str], key: &str, val: Value) -> Value {
    let mut value = base.clone();
    let mut cursor = value.as_object_mut().expect("base is an object");
    for step in path {
        cursor = cursor
            .get_mut(*step)
            .and_then(Value::as_object_mut)
            .expect("oracle path is an object");
    }
    cursor.insert(key.to_owned(), val);
    value
}

/// `base` with the top-level `key` removed.
fn oracle_without_top(base: &Value, key: &str) -> Value {
    oracle_remove_at(base, &[key])
}

/// `base` with the key at `path` removed.
fn oracle_remove_at(base: &Value, path: &[&str]) -> Value {
    let mut value = base.clone();
    let mut cursor = value.as_object_mut().expect("base is an object");
    for step in &path[..path.len() - 1] {
        cursor = cursor
            .get_mut(*step)
            .and_then(Value::as_object_mut)
            .expect("oracle path is an object");
    }
    cursor.remove(path[path.len() - 1]);
    value
}

/// The forbidden-key contract order — mask bit `i` selects
/// `AUTHORITY_FIELDS[i]` for `i < 13` and
/// `IMPLICIT_TARGET_FIELDS[i - 13]` above it. The expected outcome
/// is the first field in table order of the winning class; the
/// authority class precedes the implicit-target class regardless of
/// position, matching `scan_top_level_keys`.
fn oracle_forbidden_field(mask: u32) -> Option<Expected> {
    let authority = mask & ((1_u32 << AUTHORITY_FIELDS.len()) - 1);
    let implicit = mask >> AUTHORITY_FIELDS.len();
    if authority != 0 {
        Some(Expected::Authority(
            AUTHORITY_FIELDS[authority.trailing_zeros() as usize],
        ))
    } else if implicit != 0 {
        Some(Expected::ImplicitTarget(
            IMPLICIT_TARGET_FIELDS[implicit.trailing_zeros() as usize],
        ))
    } else {
        None
    }
}

/// `base` plus every contract key selected by `mask`, each carrying
/// `Value::Null` — the scan is `contains_key`-only, so the injected
/// value is outside the contract.
fn oracle_with_forbidden_mask(base: &Value, mask: u32) -> Value {
    let mut value = base.clone();
    let obj = value.as_object_mut().expect("base is an object");
    for (index, field) in AUTHORITY_FIELDS.iter().enumerate() {
        if mask & (1_u32 << index) != 0 {
            obj.insert((*field).to_owned(), Value::Null);
        }
    }
    for (index, field) in IMPLICIT_TARGET_FIELDS.iter().enumerate() {
        if mask & (1_u32 << (AUTHORITY_FIELDS.len() + index)) != 0 {
            obj.insert((*field).to_owned(), Value::Null);
        }
    }
    value
}

/// Deterministic finite explicit-state oracle for the GW-P02
/// (`parse_never_panics_and_errors_are_closed`), GW-P03
/// (`accepted_values_satisfy_allowlist_model`), and GW-P08
/// (`unknown_nested_keys_are_malformed`) serde parse residuals.
///
/// The finite state is: (1) every non-object top-level shape (12
/// rows); (2) the full 2^18 forbidden-key subset space on two bases —
/// the conforming request and the same request minus required
/// `project` — proving the top-level scan classification precedes
/// serde validation (524,288 rows); (3) a structural projection of
/// required-key removal, leaf type violations, optional-field
/// presence, consistency/target variant coverage, and the
/// serde#2123 wrong-position-key hole (the case the manual scan
/// exists for); (4) unknown-key injection at every owned nested
/// position — top level, `capability`, `capability.version`,
/// `schema`, `schema.version`, `target` × 3 known shapes,
/// `consistency` × 5 known kinds (13 sites).
///
/// Every row runs one `WireRequest::parse`; accepts additionally run
/// `model_allows` (GW-P03), every `Err` must stay inside the closed
/// three-variant set (GW-P02), and unknown-key rows must be
/// `MalformedRequest` (GW-P08). Excluded (the slice-41 boundary
/// stands): raw JSON bytes, duplicate keys, deep/huge JSON,
/// serde/Value internals, allocation failure, args semantics beyond
/// presence, and any whole-product guarantee.
#[allow(clippy::too_many_lines)] // exhaustive finite table stays in one oracle for auditability
#[test]
fn wire_parse_public_explicit_state_oracle() {
    let mut oracle = WireOracle::default();
    let valid = oracle_valid_base();
    let invalid = oracle_invalid_base();

    // (2) forbidden-key mask space — 2 bases × 2^18 masks.
    for mask in 0..(1_u32 << (AUTHORITY_FIELDS.len() + IMPLICIT_TARGET_FIELDS.len())) {
        for (base, base_expected) in [(&valid, Expected::Ok), (&invalid, Expected::Malformed)] {
            let expected = oracle_forbidden_field(mask).unwrap_or(base_expected);
            oracle.check(
                &oracle_with_forbidden_mask(base, mask),
                expected,
                "forbidden-mask",
            );
        }
    }

    // (1) non-object tops — serde rejects every non-map Value.
    for value in [
        Value::Null,
        Value::Bool(true),
        Value::Bool(false),
        json!(0),
        json!(-1),
        json!(1.5),
        Value::String(String::new()),
        Value::String("not-a-request".to_owned()),
        json!([]),
        json!([null]),
        json!([{}]),
        json!([{"request_id": "x"}]),
    ] {
        oracle.check(&value, Expected::Malformed, "non-object-top");
    }

    // (3a) top-level shape: empty/partial objects and optional fields.
    oracle.check(&json!({}), Expected::Malformed, "empty-object");
    oracle.check(
        &oracle_without_top(&valid, "request_id"),
        Expected::Malformed,
        "missing-request_id",
    );
    oracle.check(
        &oracle_without_top(&valid, "capability"),
        Expected::Malformed,
        "missing-capability",
    );
    oracle.check(
        &oracle_without_top(&valid, "schema"),
        Expected::Malformed,
        "missing-schema",
    );
    oracle.check(
        &oracle_without_top(&valid, "consistency"),
        Expected::Malformed,
        "missing-consistency",
    );
    oracle.check(&valid, Expected::Ok, "valid-base");
    oracle.check(
        &oracle_without_top(&valid, "target"),
        Expected::Ok,
        "no-target",
    );
    oracle.check(&oracle_without_top(&valid, "args"), Expected::Ok, "no-args");
    oracle.check(&oracle_without_top(&valid, "task"), Expected::Ok, "no-task");
    oracle.check(
        &oracle_without_top(&valid, "grant"),
        Expected::Ok,
        "no-grant",
    );
    oracle.check(
        &oracle_without_top(&valid, "idempotency_key"),
        Expected::Ok,
        "no-idempotency",
    );
    oracle.check(
        &oracle_set_at(&valid, &["target"], Value::Null),
        Expected::Ok,
        "target-null",
    );
    oracle.check(
        &oracle_set_at(&valid, &["args"], Value::Null),
        Expected::Ok,
        "args-null",
    );
    oracle.check(
        &oracle_set_at(&valid, &["args"], json!(42)),
        Expected::Ok,
        "args-number",
    );
    oracle.check(
        &oracle_set_at(&valid, &["args"], json!([1, "x", null, {"k": [true]}])),
        Expected::Ok,
        "args-nested",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["args"],
            json!({"principal": {"deep": [1, {"x": null}]}, "selection": [1, 2]}),
        ),
        Expected::Ok,
        "args-forbidden-keys",
    );
    oracle.check(
        &oracle_set_at(&valid, &["project"], json!("")),
        Expected::Ok,
        "project-empty",
    );
    oracle.check(
        &oracle_set_at(&valid, &["project"], json!(42)),
        Expected::Malformed,
        "project-number",
    );
    oracle.check(
        &oracle_set_at(&valid, &["task"], Value::Null),
        Expected::Ok,
        "task-null",
    );
    oracle.check(
        &oracle_set_at(&valid, &["task"], json!(42)),
        Expected::Malformed,
        "task-number",
    );
    oracle.check(
        &oracle_insert_at(&valid, &[], "zz-unknown", Value::Null),
        Expected::Malformed,
        "unknown-top-level",
    );

    // (3b) `request_id` leaf contract (1..=128 chars).
    oracle.check(
        &oracle_set_at(&valid, &["request_id"], json!("")),
        Expected::Malformed,
        "request-id-empty",
    );
    oracle.check(
        &oracle_set_at(&valid, &["request_id"], json!("x".repeat(129))),
        Expected::Malformed,
        "request-id-129",
    );
    oracle.check(
        &oracle_set_at(&valid, &["request_id"], json!("x".repeat(128))),
        Expected::Ok,
        "request-id-128",
    );
    oracle.check(
        &oracle_set_at(&valid, &["request_id"], json!(42)),
        Expected::Malformed,
        "request-id-number",
    );
    oracle.check(
        &oracle_set_at(&valid, &["request_id"], Value::Null),
        Expected::Malformed,
        "request-id-null",
    );

    // (3c) `capability` / `schema` shape and leaf types.
    oracle.check(
        &oracle_set_at(&valid, &["capability"], json!("x")),
        Expected::Malformed,
        "capability-string",
    );
    oracle.check(
        &oracle_set_at(&valid, &["capability"], json!({})),
        Expected::Malformed,
        "capability-empty",
    );
    oracle.check(
        &oracle_set_at(&valid, &["capability"], json!({"id": "synvelis.x"})),
        Expected::Malformed,
        "capability-no-version",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["capability"],
            json!({"id": "synvelis.x", "version": null}),
        ),
        Expected::Malformed,
        "capability-version-null",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["capability"],
            json!({"id": "synvelis.x", "version": 5}),
        ),
        Expected::Malformed,
        "capability-version-number",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["capability"],
            json!({"id": "synvelis.x", "version": {"major": 1}}),
        ),
        Expected::Malformed,
        "capability-version-no-minor",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["capability"],
            json!({"id": "synvelis.x", "version": {"major": -1, "minor": 0}}),
        ),
        Expected::Malformed,
        "capability-version-neg",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["capability"],
            json!({"id": "synvelis.x", "version": {"major": 1.5, "minor": 0}}),
        ),
        Expected::Malformed,
        "capability-version-float",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["capability"],
            json!({"id": "BAD!", "version": {"major": 1, "minor": 0}}),
        ),
        Expected::Malformed,
        "capability-id-charset",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["capability"],
            json!({"id": "", "version": {"major": 1, "minor": 0}}),
        ),
        Expected::Malformed,
        "capability-id-empty",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["capability"],
            json!({"id": "x".repeat(129), "version": {"major": 1, "minor": 0}}),
        ),
        Expected::Malformed,
        "capability-id-129",
    );
    oracle.check(
        &oracle_set_at(&valid, &["schema"], json!("x")),
        Expected::Malformed,
        "schema-string",
    );
    oracle.check(
        &oracle_set_at(&valid, &["schema"], json!({"name": "s"})),
        Expected::Malformed,
        "schema-no-version",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["schema"],
            json!({"name": "s", "version": {"major": 1}}),
        ),
        Expected::Malformed,
        "schema-version-no-minor",
    );

    // (3d) `consistency` variants, leaf types, and the wrong-position
    // key hole the manual scan exists for (serde#2123).
    oracle.check(
        &oracle_set_at(&valid, &["consistency"], Value::Null),
        Expected::Malformed,
        "consistency-null",
    );
    oracle.check(
        &oracle_set_at(&valid, &["consistency"], json!(5)),
        Expected::Malformed,
        "consistency-number",
    );
    oracle.check(
        &oracle_set_at(&valid, &["consistency"], json!({})),
        Expected::Malformed,
        "consistency-empty",
    );
    oracle.check(
        &oracle_set_at(&valid, &["consistency"], json!({"kind": "bogus"})),
        Expected::Malformed,
        "consistency-unknown-kind",
    );
    oracle.check(
        &oracle_set_at(&valid, &["consistency"], json!({"kind": "Latest"})),
        Expected::Malformed,
        "consistency-case",
    );
    oracle.check(
        &oracle_set_at(&valid, &["consistency"], json!({"kind": "read-at"})),
        Expected::Malformed,
        "consistency-read-at-no-revision",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "read-at", "revision": "5"}),
        ),
        Expected::Malformed,
        "consistency-revision-string",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "read-at", "revision": -1}),
        ),
        Expected::Malformed,
        "consistency-revision-neg",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "read-at", "revision": 1.5}),
        ),
        Expected::Malformed,
        "consistency-revision-float",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "read-at", "revision": 1.844_674_407_370_955_2e19}),
        ),
        Expected::Malformed,
        "consistency-revision-overflow",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "read-at", "revision": 0}),
        ),
        Expected::Ok,
        "consistency-read-at-0",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "read-at", "revision": u64::MAX}),
        ),
        Expected::Ok,
        "consistency-read-at-max",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "expected-revision", "revision": 7}),
        ),
        Expected::Ok,
        "consistency-expected-revision",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "fixed-snapshot", "snapshot": ""}),
        ),
        Expected::Ok,
        "consistency-snapshot-empty",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "fixed-snapshot", "snapshot": 42}),
        ),
        Expected::Malformed,
        "consistency-snapshot-number",
    );
    oracle.check(
        &oracle_set_at(&valid, &["consistency"], json!({"kind": "fixed-snapshot"})),
        Expected::Malformed,
        "consistency-snapshot-missing",
    );
    oracle.check(
        &oracle_set_at(&valid, &["consistency"], json!({"kind": "unconditional"})),
        Expected::Ok,
        "consistency-unconditional",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "latest", "revision": 5}),
        ),
        Expected::Malformed,
        "consistency-latest-foreign-revision",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "unconditional", "snapshot": "s"}),
        ),
        Expected::Malformed,
        "consistency-unconditional-foreign-snapshot",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "read-at", "revision": 0, "snapshot": "s"}),
        ),
        Expected::Malformed,
        "consistency-read-at-foreign-snapshot",
    );

    // (3e) `target` variants and leaf types.
    oracle.check(
        &oracle_set_at(&valid, &["target"], json!(5)),
        Expected::Malformed,
        "target-number",
    );
    oracle.check(
        &oracle_set_at(&valid, &["target"], json!("x")),
        Expected::Malformed,
        "target-string",
    );
    oracle.check(
        &oracle_set_at(&valid, &["target"], json!({})),
        Expected::Malformed,
        "target-empty",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "bogus", "kind": "k", "id": "i"}),
        ),
        Expected::Malformed,
        "target-unknown-shape",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "Resource", "kind": "k", "id": "i"}),
        ),
        Expected::Malformed,
        "target-shape-case",
    );
    oracle.check(
        &oracle_set_at(&valid, &["target"], json!({"kind": "k", "id": "i"})),
        Expected::Malformed,
        "target-no-shape",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "resource", "kind": "k"}),
        ),
        Expected::Malformed,
        "target-resource-no-id",
    );
    oracle.check(
        &oracle_set_at(&valid, &["target"], json!({"shape": "resource", "id": "i"})),
        Expected::Malformed,
        "target-resource-no-kind",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "resource-set", "kind": "k"}),
        ),
        Expected::Malformed,
        "target-set-no-ids",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "resource-set", "kind": "k", "ids": []}),
        ),
        Expected::Ok,
        "target-set-empty-ids",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "resource-set", "kind": "k", "ids": ["a", 1]}),
        ),
        Expected::Malformed,
        "target-set-mixed-ids",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "resource-set", "kind": "k", "ids": ["a", "b"]}),
        ),
        Expected::Ok,
        "target-set-ids",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "create", "parent_kind": "k", "parent": "p", "creates": "c"}),
        ),
        Expected::Ok,
        "target-create",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "create", "parent_kind": "k", "parent": "p"}),
        ),
        Expected::Malformed,
        "target-create-no-creates",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "resource", "kind": "k", "id": "i", "ids": ["a"]}),
        ),
        Expected::Malformed,
        "target-resource-foreign-ids",
    );
    oracle.check(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "resource-set", "kind": "k", "ids": ["a"], "id": "i"}),
        ),
        Expected::Malformed,
        "target-set-foreign-id",
    );
    oracle.check(&oracle_set_at(&valid, &["target"], json!({"shape": "create", "parent_kind": "k", "parent": "p", "creates": "c", "id": "i"})), Expected::Malformed, "target-create-foreign-id");

    // (4) GW-P08 — unknown-key injection at every owned nested
    // position. `capability`/`schema`/versions sit on the valid
    // base; `target`/`consistency` need each known-tag variant.
    oracle.check_site(
        &oracle_insert_at(&valid, &["capability"], "zz-unknown", Value::Null),
        "capability",
    );
    oracle.check_site(
        &oracle_insert_at(
            &valid,
            &["capability", "version"],
            "zz-unknown",
            Value::Null,
        ),
        "capability.version",
    );
    oracle.check_site(
        &oracle_insert_at(&valid, &["schema"], "zz-unknown", Value::Null),
        "schema",
    );
    oracle.check_site(
        &oracle_insert_at(&valid, &["schema", "version"], "zz-unknown", Value::Null),
        "schema.version",
    );
    oracle.check_site(
        &oracle_insert_at(&valid, &[], "zz-unknown", Value::Null),
        "top-level",
    );
    oracle.check_site(
        &oracle_insert_at(
            &oracle_insert_at(&valid, &["capability"], "zz-a", Value::Null),
            &["capability"],
            "zz-b",
            json!({"deep": [1]}),
        ),
        "capability",
    );
    let target_bases = [
        (
            "target.resource",
            json!({"shape": "resource", "kind": "k", "id": "i"}),
        ),
        (
            "target.resource-set",
            json!({"shape": "resource-set", "kind": "k", "ids": ["a"]}),
        ),
        (
            "target.create",
            json!({"shape": "create", "parent_kind": "k", "parent": "p", "creates": "c"}),
        ),
    ];
    for (site, target) in target_bases {
        let base = oracle_set_at(&valid, &["target"], target);
        oracle.check_site(
            &oracle_insert_at(&base, &["target"], "zz-unknown", Value::Null),
            site,
        );
    }
    let consistency_bases = [
        ("consistency.latest", json!({"kind": "latest"})),
        (
            "consistency.unconditional",
            json!({"kind": "unconditional"}),
        ),
        (
            "consistency.read-at",
            json!({"kind": "read-at", "revision": 0}),
        ),
        (
            "consistency.expected-revision",
            json!({"kind": "expected-revision", "revision": 0}),
        ),
        (
            "consistency.fixed-snapshot",
            json!({"kind": "fixed-snapshot", "snapshot": "s"}),
        ),
    ];
    for (site, consistency) in consistency_bases {
        let base = oracle_set_at(&valid, &["consistency"], consistency);
        oracle.check_site(
            &oracle_insert_at(&base, &["consistency"], "zz-unknown", Value::Null),
            site,
        );
    }

    // Minimal objects carrying only contract keys — the scan fires
    // before serde sees the missing required fields.
    oracle.check(
        &json!({"principal": null}),
        Expected::Authority("principal"),
        "only-authority-key",
    );
    oracle.check(
        &json!({"selection": 1}),
        Expected::ImplicitTarget("selection"),
        "only-implicit-key",
    );
    oracle.check(
        &json!({"token": null, "focus": null}),
        Expected::Authority("token"),
        "authority-beats-implicit",
    );
    oracle.check(
        &json!({"role": 1, "principal": 2}),
        Expected::Authority("principal"),
        "authority-first-in-table",
    );
    oracle.check(
        &json!({"current_selection": 1, "selection": 2}),
        Expected::ImplicitTarget("selection"),
        "implicit-first-in-table",
    );
    oracle.check(
        &json!({"as_user": 1, "impersonate": 2}),
        Expected::Authority("impersonate"),
        "authority-order-mid",
    );

    // Reachability: every outcome class and every GW-P08 site must
    // have been exercised, and the row total must match the finite
    // boundary exactly.
    let structural_rows = oracle.rows - 524_288 - 12;
    assert_eq!(
        structural_rows, 97,
        "structural projection row count drifted"
    );
    assert!(oracle.accepts > 0, "accept rows must be reachable");
    assert!(oracle.malformed > 0, "malformed rows must be reachable");
    assert!(
        oracle.authority_rejects > 0,
        "authority rows must be reachable"
    );
    assert!(
        oracle.implicit_rejects > 0,
        "implicit-target rows must be reachable"
    );
    assert!(oracle.model_checked > 0, "GW-P03 model checks must run");
    assert_eq!(
        oracle.nested_unknown_sites,
        BTreeSet::from([
            "capability",
            "capability.version",
            "schema",
            "schema.version",
            "target.resource",
            "target.resource-set",
            "target.create",
            "consistency.latest",
            "consistency.unconditional",
            "consistency.read-at",
            "consistency.expected-revision",
            "consistency.fixed-snapshot",
            "top-level",
        ]),
        "every owned nested position must be exercised"
    );
}

// ── slice 44 GW-P07 forbidden-key position explicit-state oracle ──
//
// One atomic action is one complete `WireRequest::parse` over one
// immutable `serde_json::Value`; accepts additionally run
// `model_allows` (GW-P03). The finite state and exclusions are
// documented in
// `evidence/sv659/slice44-forbidden-position-explicit-state-boundary.md`.

/// Leaf-position builder for the forbidden-key value rows — sets one
/// string leaf of `base` to the contract key `key`.
type PositionBuilder = fn(&Value, &str) -> Value;

/// Deterministic finite explicit-state oracle for the GW-P07
/// (`forbidden_keys_nested_under_args_not_rejected`) position
/// residual and the complementary boundary of the top-level-only
/// forbidden-key classification contract.
///
/// The finite state is the complete position partition of the 18
/// contract keys (13 authority + 5 implicit-target test-local
/// literals — the same lists the slice-43 oracle injects at the top
/// level):
///
/// 1. `args` subtree — every contract key at five bounded positions
///    (direct child, grandchild, great-grandchild, inside an array
///    element, under an array root) with a rotating payload value.
///    `args` is an opaque `serde_json::Value`, so all 90 rows must
///    be accepted (GW-P07; bounded depth, not arbitrary depth).
/// 2. Owned nested objects — every contract key used as a KEY inside
///    each of the 12 managed nested positions (`capability`,
///    `capability.version`, `schema`, `schema.version`, `target` × 3
///    known shapes, `consistency` × 5 known kinds). The key is an
///    ordinary unknown field there: `MalformedRequest`, never the
///    authority/implicit classification (216 rows).
/// 3. String-value leaves — every contract key STRING at 11
///    representative leaf positions covering each serde leaf type
///    the wire schema owns (bounded ref, plain `String`,
///    `Option<String>`, charset id, `Vec<String>` element, enum
///    payload string, opaque `args` value). The contract is about
///    top-level KEYS, not strings (198 rows).
/// 4. Precedence/composition — the top-level scan classifies before
///    nested deny and serde; nested deny fires independently of args
///    opacity; unknown-tag positions and non-string leaves still end
///    `MalformedRequest` (14 rows).
///
/// Every row runs one `WireRequest::parse`; accepts additionally run
/// `model_allows` (GW-P03), every `Err` must stay inside the closed
/// three-variant set (GW-P02), and no non-top-level position may
/// produce `Authority`/`ImplicitTarget` — the per-row expectation
/// makes any classification leak a mismatch. Excluded (the slice-43
/// boundary stands): arbitrary args depth, args schema semantics at
/// `Gateway::bind`, raw JSON bytes, duplicate keys, deep/huge JSON,
/// serde/Value internals, allocation failure, and any whole-product
/// guarantee.
#[allow(clippy::too_many_lines)] // exhaustive finite table stays in one oracle for auditability
#[test]
fn wire_forbidden_position_explicit_state_oracle() {
    let mut oracle = WireOracle::default();
    let valid = oracle_valid_base();
    let contract_keys: Vec<&'static str> = AUTHORITY_FIELDS
        .iter()
        .chain(IMPLICIT_TARGET_FIELDS.iter())
        .copied()
        .collect();

    // (1) `args` subtree — opaque at every bounded depth. The
    // payload rotates through six JSON shapes so acceptance cannot
    // depend on the carried value.
    let args_payloads = [
        Value::Null,
        json!("payload"),
        json!(7),
        json!(true),
        json!({"nested": []}),
        json!([1, "two", null]),
    ];
    for (key_index, key) in contract_keys.iter().copied().enumerate() {
        let mut leaf = Map::new();
        leaf.insert(
            key.to_owned(),
            args_payloads[key_index % args_payloads.len()].clone(),
        );
        let leaf = Value::Object(leaf);
        let positions: [(&'static str, Value); 5] = [
            ("args.child", leaf.clone()),
            ("args.grandchild", json!({"a": leaf.clone()})),
            ("args.great-grandchild", json!({"a": {"b": leaf.clone()}})),
            ("args.array-element", json!({"a": [{"b": leaf.clone()}]})),
            ("args.array-root", json!([[{"a": leaf}]])),
        ];
        for (site, args) in positions {
            let req = oracle_set_at(&valid, &["args"], args);
            oracle.check_position(&req, Expected::Ok, &format!("args/{key}"), site);
        }
    }

    // (2) owned nested objects — a contract key used as a KEY inside
    // a managed nested object is an ordinary unknown field:
    // `MalformedRequest`, never the authority/implicit classification.
    for (site, path) in [
        ("capability", &["capability"][..]),
        ("capability.version", &["capability", "version"][..]),
        ("schema", &["schema"][..]),
        ("schema.version", &["schema", "version"][..]),
    ] {
        for key in contract_keys.iter().copied() {
            let req = oracle_insert_at(&valid, path, key, Value::Null);
            oracle.check_position(
                &req,
                Expected::Malformed,
                &format!("nested/{site}/{key}"),
                site,
            );
        }
    }
    for (site, target) in [
        (
            "target.resource",
            json!({"shape": "resource", "kind": "source", "id": "source-0000000000000000000000000000000a"}),
        ),
        (
            "target.resource-set",
            json!({"shape": "resource-set", "kind": "source", "ids": ["source-0000000000000000000000000000000a"]}),
        ),
        (
            "target.create",
            json!({"shape": "create", "parent_kind": "kind", "parent": "parent-1", "creates": "created-1"}),
        ),
    ] {
        let base = oracle_set_at(&valid, &["target"], target);
        for key in contract_keys.iter().copied() {
            let req = oracle_insert_at(&base, &["target"], key, Value::Null);
            oracle.check_position(
                &req,
                Expected::Malformed,
                &format!("nested/{site}/{key}"),
                site,
            );
        }
    }
    for (site, consistency) in [
        ("consistency.latest", json!({"kind": "latest"})),
        (
            "consistency.unconditional",
            json!({"kind": "unconditional"}),
        ),
        (
            "consistency.read-at",
            json!({"kind": "read-at", "revision": 0}),
        ),
        (
            "consistency.expected-revision",
            json!({"kind": "expected-revision", "revision": 0}),
        ),
        (
            "consistency.fixed-snapshot",
            json!({"kind": "fixed-snapshot", "snapshot": "snap-1"}),
        ),
    ] {
        let base = oracle_set_at(&valid, &["consistency"], consistency);
        for key in contract_keys.iter().copied() {
            let req = oracle_insert_at(&base, &["consistency"], key, Value::Null);
            oracle.check_position(
                &req,
                Expected::Malformed,
                &format!("nested/{site}/{key}"),
                site,
            );
        }
    }

    // (3) contract key STRINGS as values — the forbidden contract is
    // about top-level KEYS, not strings. Every contract key is a
    // valid string at each covered leaf type.
    let value_positions: [(&'static str, PositionBuilder); 11] = [
        ("request_id", |b, k| {
            oracle_set_at(b, &["request_id"], json!(k))
        }),
        ("project", |b, k| oracle_set_at(b, &["project"], json!(k))),
        ("task", |b, k| oracle_set_at(b, &["task"], json!(k))),
        ("grant", |b, k| oracle_set_at(b, &["grant"], json!(k))),
        ("idempotency_key", |b, k| {
            oracle_set_at(b, &["idempotency_key"], json!(k))
        }),
        ("schema.name", |b, k| {
            oracle_set_at(b, &["schema", "name"], json!(k))
        }),
        ("capability.id", |b, k| {
            oracle_set_at(b, &["capability", "id"], json!(k))
        }),
        ("target.id", |b, k| {
            oracle_set_at(
                b,
                &["target"],
                json!({"shape": "resource", "kind": "source", "id": k}),
            )
        }),
        ("target.ids", |b, k| {
            oracle_set_at(
                b,
                &["target"],
                json!({"shape": "resource-set", "kind": "source", "ids": [k]}),
            )
        }),
        ("consistency.snapshot", |b, k| {
            oracle_set_at(
                b,
                &["consistency"],
                json!({"kind": "fixed-snapshot", "snapshot": k}),
            )
        }),
        ("args.value", |b, k| {
            oracle_set_at(b, &["args"], json!({"v": k}))
        }),
    ];
    for (site, build) in value_positions {
        for key in contract_keys.iter().copied() {
            let req = build(&valid, key);
            oracle.check_position(&req, Expected::Ok, &format!("value/{site}/{key}"), site);
        }
    }

    // (4) precedence and composition — the top-level scan classifies
    // before nested deny and serde; nested deny fires independently
    // of args opacity; unknown-tag positions and non-string leaves
    // still end `MalformedRequest`.
    oracle.check_position(
        &oracle_insert_at(&valid, &[], "principal", Value::Null),
        Expected::Authority("principal"),
        "top-authority-minimal",
        "top-level",
    );
    oracle.check_position(
        &oracle_insert_at(&valid, &[], "selection", Value::Null),
        Expected::ImplicitTarget("selection"),
        "top-implicit-minimal",
        "top-level",
    );
    let args_with_selection = oracle_set_at(&valid, &["args"], json!({"selection": null}));
    let args_with_principal = oracle_set_at(&valid, &["args"], json!({"principal": null}));
    oracle.check_position(
        &oracle_insert_at(&args_with_selection, &[], "principal", Value::Null),
        Expected::Authority("principal"),
        "top-authority-over-args",
        "top-level",
    );
    oracle.check_position(
        &oracle_insert_at(&args_with_principal, &[], "selection", Value::Null),
        Expected::ImplicitTarget("selection"),
        "top-implicit-over-args",
        "top-level",
    );
    let capability_with_principal =
        oracle_insert_at(&valid, &["capability"], "principal", Value::Null);
    oracle.check_position(
        &oracle_insert_at(&capability_with_principal, &[], "token", Value::Null),
        Expected::Authority("token"),
        "top-authority-over-nested",
        "top-level",
    );
    oracle.check_position(
        &oracle_set_at(
            &capability_with_principal,
            &["args"],
            json!({"selection": null}),
        ),
        Expected::Malformed,
        "nested-plus-args",
        "capability",
    );
    oracle.check_position(
        &oracle_insert_at(
            &capability_with_principal,
            &["schema"],
            "token",
            Value::Null,
        ),
        Expected::Malformed,
        "two-nested-forbidden",
        "capability",
    );
    oracle.check_position(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "bogus", "kind": "k", "id": "i", "principal": null}),
        ),
        Expected::Malformed,
        "target-unknown-shape-forbidden",
        "target.unknown-shape",
    );
    oracle.check_position(
        &oracle_set_at(
            &valid,
            &["consistency"],
            json!({"kind": "bogus", "principal": null}),
        ),
        Expected::Malformed,
        "consistency-unknown-kind-forbidden",
        "consistency.unknown-kind",
    );
    oracle.check_position(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "principal", "kind": "k", "id": "i"}),
        ),
        Expected::Malformed,
        "target-forbidden-shape-tag",
        "target.shape-tag",
    );
    oracle.check_position(
        &oracle_set_at(&valid, &["consistency"], json!({"kind": "selection"})),
        Expected::Malformed,
        "consistency-forbidden-kind-tag",
        "consistency.kind-tag",
    );
    oracle.check_position(
        &oracle_remove_at(&args_with_principal, &["project"]),
        Expected::Malformed,
        "args-forbidden-missing-project",
        "args.child",
    );
    oracle.check_position(
        &oracle_set_at(
            &valid,
            &["target"],
            json!({"shape": "resource-set", "kind": "k", "ids": [{"principal": 1}]}),
        ),
        Expected::Malformed,
        "target-ids-object-forbidden",
        "target.resource-set",
    );
    oracle.check_position(
        &oracle_set_at(
            &valid,
            &["args"],
            json!({"principal": {"a": {"selection": [1]}}}),
        ),
        Expected::Ok,
        "args-multi-depth",
        "args.deep-mixed",
    );

    // Reachability: every outcome class and every declared position
    // site must have been exercised, and the row total must match
    // the finite boundary exactly (18 keys × (5 args + 12 nested +
    // 11 value) + 14 precedence rows = 518).
    assert_eq!(oracle.rows, 518, "position oracle row count drifted");
    assert!(oracle.accepts > 0, "accept rows must be reachable");
    assert!(oracle.malformed > 0, "malformed rows must be reachable");
    assert!(
        oracle.authority_rejects > 0,
        "authority rows must be reachable"
    );
    assert!(
        oracle.implicit_rejects > 0,
        "implicit-target rows must be reachable"
    );
    assert!(oracle.model_checked > 0, "GW-P03 model checks must run");
    assert_eq!(
        oracle.position_sites,
        BTreeSet::from([
            "args.array-element",
            "args.array-root",
            "args.child",
            "args.deep-mixed",
            "args.grandchild",
            "args.great-grandchild",
            "args.value",
            "capability",
            "capability.id",
            "capability.version",
            "consistency.expected-revision",
            "consistency.fixed-snapshot",
            "consistency.kind-tag",
            "consistency.latest",
            "consistency.read-at",
            "consistency.snapshot",
            "consistency.unconditional",
            "consistency.unknown-kind",
            "grant",
            "idempotency_key",
            "project",
            "request_id",
            "schema",
            "schema.name",
            "schema.version",
            "target.create",
            "target.id",
            "target.ids",
            "target.resource",
            "target.resource-set",
            "target.shape-tag",
            "target.unknown-shape",
            "task",
            "top-level",
        ]),
        "every declared forbidden-key position must be exercised"
    );
}

// ── slice 46 GW-P07 args depth bounded projection ──
//
// slice 44 pinned contract-key positions under `args` at ≤ 2 object
// edges plus array positions; slice 46 pushes the same position
// partition deeper — the finite projection of the "arbitrary-depth
// args" residual named by slices 44/45. `args` remains an opaque
// `serde_json::Value`: every row must be accepted (GW-P07), and
// `model_allows` re-checks the accept side (GW-P03). The boundary doc
// is `evidence/sv659/slice46-args-depth-explicit-state-boundary.md`.

/// Deterministic finite explicit-state oracle for the GW-P07
/// (`forbidden_keys_nested_under_args_not_rejected`) depth residual.
///
/// The finite state is the deep-position partition of the same 18
/// contract keys (13 authority + 5 implicit-target test-local
/// literals):
///
/// 1. `args` subtree at depth — every contract key as an object KEY
///    inside `args` at seven deeper positions: pure object chains of
///    4/6/8 edges, two mixed object↔array nestings, a four-level
///    array root, and a wide object (8 siblings) carrying a deep
///    chain (126 rows, all `Ok`).
/// 2. Contract key STRINGS as values at a deep `args` position — the
///    contract is about top-level KEYS, not strings (18 rows).
/// 3. Precedence/composition — top-level classification still wins
///    over arbitrarily deep args content, nested owned-object deny
///    still fires independently of args depth, and serde validity is
///    still enforced (4 rows).
///
/// Excluded (the slice-43/44/45 boundary stands): unbounded args
/// depth and shape — this oracle pins depth ≤ 8 — args schema
/// semantics at `Gateway::bind` (the slice-45/46 `bind_args` oracles
/// own that seam), raw JSON bytes, duplicate keys, deep/huge JSON,
/// serde/Value internals, allocation failure, and any whole-product
/// guarantee.
#[allow(clippy::too_many_lines)] // exhaustive finite table stays in one oracle for auditability
#[test]
fn wire_args_depth_explicit_state_oracle() {
    let mut oracle = WireOracle::default();
    let valid = oracle_valid_base();
    let contract_keys: Vec<&'static str> = AUTHORITY_FIELDS
        .iter()
        .chain(IMPLICIT_TARGET_FIELDS.iter())
        .copied()
        .collect();

    // (1) `args` subtree at depth — every contract key as an object
    // KEY whose parent object sits at a deeper `args` position. The
    // payload rotates through the same six JSON shapes as slice 44 so
    // acceptance cannot depend on the carried value.
    let args_payloads = [
        Value::Null,
        json!("payload"),
        json!(7),
        json!(true),
        json!({"nested": []}),
        json!([1, "two", null]),
    ];
    for (key_index, key) in contract_keys.iter().copied().enumerate() {
        let mut leaf = Map::new();
        leaf.insert(
            key.to_owned(),
            args_payloads[key_index % args_payloads.len()].clone(),
        );
        let leaf = Value::Object(leaf);
        // Pure object chains built programmatically: `names` wraps
        // `leaf` so the contract key's parent object sits `names.len()`
        // edges below `args` (distinct letters keep paths readable).
        let chain = |names: &[&str]| {
            let mut v = leaf.clone();
            for name in names.iter().rev() {
                let mut m = Map::new();
                m.insert((*name).to_owned(), v);
                v = Value::Object(m);
            }
            v
        };
        let positions: [(&'static str, Value); 7] = [
            // Pure object chains — the contract key's parent object
            // sits 4, 6, and 8 edges below `args`.
            ("args.chain-4", chain(&["a", "b", "c", "d"])),
            ("args.chain-6", chain(&["a", "b", "c", "d", "e", "f"])),
            (
                "args.chain-8",
                chain(&["a", "b", "c", "d", "e", "f", "g", "h"]),
            ),
            // Mixed object↔array nestings.
            (
                "args.mixed-arrays",
                json!({"a": [{"b": [{"c": leaf.clone()}]}]}),
            ),
            (
                "args.mixed-alt",
                json!({"a": [{"b": {"c": [{"d": leaf.clone()}]}}]}),
            ),
            // Array-only descent from the `args` root.
            ("args.array-root-deep", json!([[[[leaf.clone()]]]])),
            // Breadth must not matter: eight ordinary siblings plus a
            // deep chain inside the same `args` object.
            (
                "args.wide-deep",
                json!({
                    "w0": 0, "w1": 1, "w2": 2, "w3": 3,
                    "w4": 4, "w5": 5, "w6": 6, "w7": 7,
                    "chain": {"a": {"b": {"c": leaf}}},
                }),
            ),
        ];
        for (site, args) in positions {
            let req = oracle_set_at(&valid, &["args"], args);
            oracle.check_position(&req, Expected::Ok, &format!("args/{key}"), site);
        }
    }

    // (2) contract key STRINGS as values at a deep `args` position —
    // the forbidden contract is about top-level KEYS, not strings.
    for key in &contract_keys {
        let req = oracle_set_at(&valid, &["args"], json!({"a": {"b": {"c": {"d": key}}}}));
        oracle.check_position(
            &req,
            Expected::Ok,
            &format!("deep-value/{key}"),
            "args.deep-value",
        );
    }

    // (3) precedence and composition — top-level classification wins
    // over arbitrarily deep args content; nested owned-object deny
    // fires independently of args depth; serde validity is still
    // enforced.
    // Contract keys six edges below `args`, built programmatically.
    let mut deep_args = json!({"principal": null, "selection": [1]});
    for name in ["a", "b", "c", "d", "e", "f"].iter().rev() {
        let mut m = Map::new();
        m.insert((*name).to_owned(), deep_args);
        deep_args = Value::Object(m);
    }
    let deep_base = oracle_set_at(&valid, &["args"], deep_args.clone());
    oracle.check_position(
        &oracle_insert_at(&deep_base, &[], "token", Value::Null),
        Expected::Authority("token"),
        "top-authority-over-deep-args",
        "top-level",
    );
    oracle.check_position(
        &oracle_insert_at(&deep_base, &[], "focus", Value::Null),
        Expected::ImplicitTarget("focus"),
        "top-implicit-over-deep-args",
        "top-level",
    );
    let capability_with_deep_args = oracle_set_at(
        &oracle_insert_at(&valid, &["capability"], "zz-unknown", Value::Null),
        &["args"],
        deep_args,
    );
    oracle.check_position(
        &capability_with_deep_args,
        Expected::Malformed,
        "deep-args-plus-nested-deny",
        "capability",
    );
    oracle.check_position(
        &oracle_remove_at(&deep_base, &["project"]),
        Expected::Malformed,
        "deep-args-missing-project",
        "args.deep-precedence",
    );

    // Reachability: every outcome class and every declared position
    // site must have been exercised, and the row total must match the
    // finite boundary exactly (18 keys × (7 deep positions + 1 deep
    // value) + 4 precedence rows = 148).
    assert_eq!(oracle.rows, 148, "depth oracle row count drifted");
    assert!(oracle.accepts > 0, "accept rows must be reachable");
    assert!(oracle.malformed > 0, "malformed rows must be reachable");
    assert!(
        oracle.authority_rejects > 0,
        "authority rows must be reachable"
    );
    assert!(
        oracle.implicit_rejects > 0,
        "implicit-target rows must be reachable"
    );
    assert!(oracle.model_checked > 0, "GW-P03 model checks must run");
    assert_eq!(
        oracle.position_sites,
        BTreeSet::from([
            "args.array-root-deep",
            "args.chain-4",
            "args.chain-6",
            "args.chain-8",
            "args.deep-precedence",
            "args.deep-value",
            "args.mixed-alt",
            "args.mixed-arrays",
            "args.wide-deep",
            "capability",
            "top-level",
        ]),
        "every declared deep position must be exercised"
    );
}

#[cfg(kani)]
mod proofs {
    use super::{AUTHORITY_FIELDS, IMPLICIT_TARGET_FIELDS};
    use synvelis_gateway::wire::{TopLevelScanRejection, scan_top_level_keys};

    fn contains(fields: &[&str], mask: u16, key: &str) -> bool {
        fields
            .iter()
            .position(|field| *field == key)
            .is_some_and(|index| mask & (1 << index) != 0)
    }

    #[kani::proof]
    #[kani::unwind(24)]
    fn top_level_authorization_scan_bounded() {
        let authority = kani::any::<u16>() & ((1 << AUTHORITY_FIELDS.len()) - 1);
        let implicit = kani::any::<u16>() & ((1 << IMPLICIT_TARGET_FIELDS.len()) - 1);

        // 値を渡さず、独立した契約リテラルを完全一致で照合する。
        let actual = scan_top_level_keys(|key| {
            contains(AUTHORITY_FIELDS, authority, key)
                || contains(IMPLICIT_TARGET_FIELDS, implicit, key)
        });
        let expected = if authority != 0 {
            Some(TopLevelScanRejection::Authority(
                AUTHORITY_FIELDS[authority.trailing_zeros() as usize],
            ))
        } else if implicit != 0 {
            Some(TopLevelScanRejection::ImplicitTarget(
                IMPLICIT_TARGET_FIELDS[implicit.trailing_zeros() as usize],
            ))
        } else {
            None
        };
        assert_eq!(actual, expected);
        kani::cover!(authority == 0 && implicit == 0, "scan success");
        kani::cover!(authority != 0 && implicit == 0, "authority only");
        kani::cover!(authority == 0 && implicit != 0, "implicit target only");
        kani::cover!(authority != 0 && implicit != 0, "both classes");
    }
}
