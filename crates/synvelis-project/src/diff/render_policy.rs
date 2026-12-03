//! `Project::render_policy` の presence-aware opaque leaf 符号化。
//!
//! canonical encoding の正本は diff engine に置き、apply は同じ表現を
//! fingerprint と transplant payload に再利用する。これにより compare
//! surface と apply surface の encoding が分岐しない。policy 値自体は
//! opaque JSON であり、どちらの surface も内部 key を解釈しない。

use serde_json::Value;

/// `value` を deterministic JSON として書き出す。object key は再帰的に
/// sort し、array は順序を保持し、number は serialized 表現の区別
/// （`1` と `1.0`）を保つ。
pub(crate) fn write_canonical_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => {
            out.push_str(
                &serde_json::to_string(s).expect("JSON string serialization is infallible"),
            );
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(
                    &serde_json::to_string(key)
                        .expect("JSON object key serialization is infallible"),
                );
                out.push(':');
                write_canonical_json(&map[*key], out);
            }
            out.push('}');
        }
    }
}

/// presence と exact opaque value を 1 つの string leaf に符号化する:
/// `None` → `"absent"`、`Some(v)` → `"present:{canonical-json}"`。
pub(crate) fn render_policy_leaf(policy: Option<&Value>) -> Value {
    let encoded = match policy {
        None => "absent".to_owned(),
        Some(value) => {
            let mut canonical = String::new();
            write_canonical_json(value, &mut canonical);
            format!("present:{canonical}")
        }
    };
    Value::String(encoded)
}

/// [`render_policy_leaf`] の string を presence と exact opaque JSON value
/// へ復号する。canonical round-trip check により、不正または非 canonical
/// な payload shape を黙って正規化せず拒否する。
pub(crate) fn decode_render_policy_leaf(encoded: &str) -> Result<Option<Value>, String> {
    if encoded == "absent" {
        return Ok(None);
    }
    let Some(canonical) = encoded.strip_prefix("present:") else {
        return Err("render_policy leaf is neither `absent` nor `present:<json>`".into());
    };
    let value: Value = serde_json::from_str(canonical)
        .map_err(|e| format!("render_policy leaf payload is invalid JSON: {e}"))?;
    let mut round_trip = String::new();
    write_canonical_json(&value, &mut round_trip);
    if round_trip != canonical {
        return Err("render_policy leaf payload is not canonical JSON".into());
    }
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaf_round_trip_preserves_exact_opaque_json() {
        let value = serde_json::json!({
            "z": [1, 1.0, null, true],
            "a": { "nested": "value" }
        });
        let leaf = render_policy_leaf(Some(&value));
        let encoded = leaf.as_str().unwrap();
        assert_eq!(decode_render_policy_leaf(encoded).unwrap(), Some(value));
    }

    #[test]
    fn leaf_decode_rejects_noncanonical_shape() {
        assert!(decode_render_policy_leaf("present:{\"z\":1,\"a\":2}").is_err());
        assert!(decode_render_policy_leaf("null").is_err());
        assert!(decode_render_policy_leaf("present:").is_err());
    }
}
