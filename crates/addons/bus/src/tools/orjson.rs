//! Port of `odoo/addons/bus/tools/orjson.py` (unit bus-tls-bus_dispatcher).
//!
//! orjson support is dropped and will be removed later; this is kept for
//! backwards-compatibility. The module is the compact-JSON boundary of the
//! bus: `dumps` returns bytes, `loads` parses str or bytes.

use odoo::prelude::*;

/// `dumps(value)` (orjson.py:7): `json.dumps(value, separators=(",", ":"))`,
/// encoded. `Value::to_json()` applies the shapes Odoo's `json_default`
/// handles (datetimes as strings, mappings, ...).
pub fn dumps(value: &Value) -> OdooResult<Vec<u8>> {
    serde_json::to_vec(&value.to_json())
        .map_err(|e| OdooError::internal(format!("cannot serialize value: {e}")))
}

/// `loads(value)` (orjson.py:14): parse a str or bytes payload.
pub fn loads(value: impl AsRef<[u8]>) -> OdooResult<Value> {
    let json: serde_json::Value = serde_json::from_slice(value.as_ref())
        .map_err(|e| OdooError::internal(format!("{e}")))?;
    Ok(Value::from_json(json))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `dumps` renders compact json (no spaces, like `separators=(",", ":")`).
    #[test]
    fn test_dumps_compact() {
        let value = v!({"id": 3, "message": v!({"type": "notification_type", "payload": v!(["x", 1])})});
        let bytes = dumps(&value).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            r#"{"id":3,"message":{"type":"notification_type","payload":["x",1]}}"#,
        );
        // a bare list and a bare scalar serialize like Python's json.dumps
        assert_eq!(String::from_utf8(dumps(&v!([1, 2])).unwrap()).unwrap(), "[1,2]");
        assert_eq!(String::from_utf8(dumps(&v!(true)).unwrap()).unwrap(), "true");
    }

    /// `loads` parses what `dumps` produced; malformed json raises like the
    /// Python `json.JSONDecodeError` (an `OdooError` here).
    #[test]
    fn test_loads_round_trip() {
        let value = v!({"a": 1, "b": v!([null, "x", true])});
        let parsed = loads(&dumps(&value).unwrap()).unwrap();
        assert!(parsed.py_eq(&value));
        // tuples come back as arrays through json, like in Python
        let parsed = loads(b"[1,2]").unwrap();
        assert_eq!(parsed, v!([1, 2]));
        assert!(loads(b"{not json").is_err());
    }
}
