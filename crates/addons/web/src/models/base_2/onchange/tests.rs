//! Tests of the onchange driver: the fixture registry installs the
//! registered `onchange` method of this unit and an `@api.onchange('name')`
//! stand-in on `test.model`; the `web_read` resolver reads the record cache
//! (see `snapshot/tests.rs`) — no database involved. The expectations follow
//! the Python `onchange` (models.py:2252-2469): the first call fills the
//! defaults, the onchange methods run per modified field, and the result
//! holds `value` (the snapshot diff) and `warning` (the formatted warnings).

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::prelude::*;

use super::translate_is_true;
use crate::models::base_2::snapshot;
use crate::models::base_2::test_util;

/// The cache-reading `web_read` stub of the snapshot tests (the first
/// installation wins; a second call is a no-op).
fn install_web_read_stub() {
    let stub: snapshot::SharedWebRead = std::sync::Arc::new(move |record: &Records, spec: &Object| {
        let record = record.clone();
        let spec = spec.clone();
        Box::pin(async move {
            let mut values = Object::new();
            let id = record.ids().first().cloned().unwrap_or(Id::Db(0));
            values.insert(
                "id".to_string(),
                id.as_i64().map(Value::Int).unwrap_or(Value::Bool(false)),
            );
            for name in spec.keys() {
                let field = record.class().get_field(name)?;
                values.insert(name.clone(), record.env().cache().get(&record, field).await?);
            }
            // the resolver returns the `web_read` dict itself
            Ok(values)
        })
    });
    snapshot::set_web_read_resolver(stub);
}

#[tokio::test]
async fn test_onchange_batch_requires_an_empty_self() {
    let (env, class) = test_util::onchange_fixture();
    // Python: assert not self, "self must be empty"
    let recs = Records::new(env, class, vec![Id::Db(1)]);
    let err = recs
        .call("onchange_batch", &[v!([v!({})]), v!([]), v!({})], &Object::new())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("self must be empty"), "{err}");
}

#[tokio::test]
async fn test_onchange_first_call_runs_methods_and_formats_warning() {
    install_web_read_stub();
    let (env, class) = test_util::onchange_fixture();
    let recs = Records::new(env, class, ());

    let ret = recs
        .call(
            "onchange",
            &[v!({"name": "Test"}), v!([]), v!({"name": v!({}), "state": v!({})})],
            &Object::new(),
        )
        .await
        .unwrap();
    let Ret::Value(Value::Object(result)) = ret else {
        panic!("expected the onchange result dict");
    };

    // the values of the record, in the format of web_read
    let value = result.get("value").and_then(Value::as_object).expect("the value dict");
    assert_eq!(value.get("name").and_then(Value::as_str), Some("Test"));
    // the onchange method applied {'state': 'done'} on the record, and the
    // diff sends it back
    assert_eq!(value.get("state").and_then(Value::as_str), Some("done"));
    assert_eq!(value.get("id"), None, "the NewId is discarded from the diff");

    // the warning is formatted (an empty type becomes 'dialog')
    let warning = result.get("warning").and_then(Value::as_object).expect("the warning dict");
    assert_eq!(warning.get("title").and_then(Value::as_str), Some("Watch out"));
    assert_eq!(warning.get("message").and_then(Value::as_str), Some("Name changed"));
    assert_eq!(warning.get("type").and_then(Value::as_str), Some("dialog"));
    assert!(result.get("warnings").is_none(), "the warnings list is popped");
}

#[tokio::test]
async fn test_onchange_skips_unknown_fields() {
    install_web_read_stub();
    let (env, class) = test_util::onchange_fixture();
    let recs = Records::new(env, class, ());

    // a field_name outside the model fields: the result is an empty dict
    let ret = recs
        .call(
            "onchange",
            &[v!({"name": "Test"}), v!(["nope"]), v!({"name": v!({})})],
            &Object::new(),
        )
        .await
        .unwrap();
    let Ret::Value(Value::Object(result)) = ret else {
        panic!("expected the onchange result dict");
    };
    assert!(result.is_empty(), "unknown field names return {{}}, got {result:?}");
}

#[test]
fn test_translate_is_true() {
    use odoo_orm::fields::FieldDef;

    let translated = FieldDef::char("name").translate(true);
    assert!(translate_is_true(&translated), "translate=True is recognized");
    let plain = FieldDef::char("code");
    assert!(!translate_is_true(&plain), "a plain field is not translated");
}
