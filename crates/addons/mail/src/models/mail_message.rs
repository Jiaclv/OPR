//! Port of `odoo/addons/mail/models/mail_message.py` lines 1-97 (unit
//! mail-mdl-mail_message): the module constants (`_image_dataurl`,
//! `MAX_COMODELS_FOR_DOMAIN`, `MAX_SEARCH_LIMIT`, `SHARE_DOMAIN`,
//! `MESSAGE_SEARCH_FILTERS`) and the two module-level helpers
//! `exists_in_cache` / `_find_allowed_doc_ids`, shared by the `mail.message`
//! methods (unit mail-mdl-mail_message_2) and the other mail units.
//!
//! No model class is defined in this range of the Python file, so `defs()`
//! is empty.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_tools::constants::IN_MAX;

/// `_image_dataurl` (mail_message.py:29): the embedded base64 images of a
/// message body — group 1 is the `data:image/...` prefix, group 2 the base64
/// payload, group 3 the ending quote of the `src` attribute and group 4 the
/// optional ` data-filename="..."`.
pub static IMAGE_DATAURL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(data:image/[a-z]+?);base64,([a-z0-9+/\n]{3,}=*)\n*(['"])(?: data-filename="([^"]*)")?"#)
        .expect("valid _image_dataurl regex")
});

/// `MAX_COMODELS_FOR_DOMAIN` (mail_message.py:31). The same constant exists
/// in `ir_attachment.py`; the Python module redefines it.
pub const MAX_COMODELS_FOR_DOMAIN: usize = 5;

/// `MAX_SEARCH_LIMIT` (mail_message.py:32).
pub const MAX_SEARCH_LIMIT: i64 = IN_MAX * 10;

/// `MESSAGE_SEARCH_FILTERS` (mail_message.py:41): the supported
/// `search_filter` values of `_message_fetch` (kept in sync with
/// `MESSAGE_SEARCH_FILTERS` in
/// `addons/mail/static/src/core/common/search_message_input.js`).
pub const MESSAGE_SEARCH_FILTERS: [&str; 4] = ["messages", "notes", "activities", "changes"];

/// `SHARE_DOMAIN` (mail_message.py:33): non-tracking, non-internal messages
/// with a non-internal subtype — what public/portal users may see. The
/// Python module builds it once at import; the port builds it on every call
/// (a `Domain` is not `Copy`).
pub fn share_domain() -> Domain {
    Domain::condition("message_type", "!=", CondValue::from_value("tracking"))
        .and_(Domain::condition("is_internal", "=", CondValue::from_value(false)))
        .and_(Domain::condition("subtype_id.internal", "=", CondValue::from_value(false)))
}

/// `_logger = logging.getLogger(__name__)` (mail_message.py:28): the logger
/// name of the Python module (the port logs through the `log` crate).
pub const LOGGER_NAME: &str = "odoo.addons.mail.models.mail_message";

/// ``{document_model_name: {document_id: set(message_ids)}}``: the
/// `model_ids` argument of [`find_allowed_doc_ids`] (the Python dict of
/// message ids per model / document ids, built by
/// `_filter_accessible_from_query`). BTreeMaps because the traversal order of
/// the Python dicts has no effect: the result is a set of message ids.
pub type DocIdsByModel = BTreeMap<String, BTreeMap<i64, Vec<i64>>>;

/// `exists_in_cache(records, *, hint_field='')` (mail_message.py:44): like
/// `Model.exists()`, but checks the cache when possible and avoids a call to
/// `Model.exists()` — read one stored prefetchable field in sudo; when it
/// raises `MissingError`, fall back on `exists()`.
///
/// The Python `try/except MissingError` wraps the whole probe: the port
/// spells it out with a match on the error (pass an empty string for the
/// Python default `hint_field=''`).
pub async fn exists_in_cache(records: &Records, hint_field: &str) -> OdooResult<Records> {
    // see test_record_unlinked_orphan_activities
    // TODO once cache pollution is solved, move this into Model.fetch()
    let probe = async {
        if !hint_field.is_empty() {
            records.sudo(true).mapped(hint_field).await?;
            return Ok(true);
        }
        for field in records.class().fields.values() {
            if is_cache_probe_field(records, field).await {
                records.sudo(true).mapped(&field.name).await?;
                return Ok(true);
            }
        }
        Ok(false)
    };
    match probe.await {
        Ok(true) => Ok(records.clone()),
        // Python: `except MissingError: pass` and the fall-through when no
        // field could be probed
        Ok(false) | Err(OdooError::MissingError(_)) => records.exists().await,
        Err(err) => Err(err),
    }
}

/// `field.store and field.column_type and field.prefetch is True and
/// records._has_field_access(field, 'read')`: whether reading ``field`` is a
/// valid cache probe of `exists_in_cache` (a stored, prefetchable column the
/// user may read).
async fn is_cache_probe_field(records: &Records, field: &FieldDef) -> bool {
    if field.store == Some(false) || field.column_type().is_none() || field.prefetch != Some(true) {
        return false;
    }
    records.has_field_access(field, "read").await.unwrap_or(false)
}

/// `_find_allowed_doc_ids(env, model_ids, operation)` (mail_message.py:66):
/// filter out communication records (messages, activities) that the user
/// cannot read due to missing document access.
///
/// ``model_ids`` gives message IDs per model / document IDs (see
/// [`DocIdsByModel`]); the return value is the set of allowed message IDs to
/// read, based on the document check.
///
/// The `(domain, operation)` pairs of
/// `_mail_get_operation_for_mail_message_operation` travel through the
/// dynamic call as `[[domain, operation], ...]` — the domain in its legacy
/// list form (`Domain::iter_legacy`), read back with `Domain::new_internal`.
pub async fn find_allowed_doc_ids(
    env: &Environment,
    model_ids: &DocIdsByModel,
    operation: &str,
) -> OdooResult<BTreeSet<i64>> {
    let mut allowed_ids = BTreeSet::new();
    for (doc_model, doc_dict) in model_ids {
        // Python: `if doc_model not in env: continue`
        if !env.contains_model(doc_model) {
            continue;
        }
        let doc_ids = doc_dict.keys().copied().collect::<Vec<i64>>();
        let mut documents = exists_in_cache(&env.model(doc_model).browse(doc_ids), "").await?;
        // `documents._mail_get_operation_for_mail_message_operation(operation)`
        let Ret::Value(pairs) = documents
            .call("_mail_get_operation_for_mail_message_operation", &[Value::from(operation)], &Object::new())
            .await?
        else {
            return Err(OdooError::internal(
                "_mail_get_operation_for_mail_message_operation did not return a list of (domain, operation)",
            ));
        };
        for pair in pairs.as_slice().ok_or_else(|| {
            OdooError::internal("_mail_get_operation_for_mail_message_operation did not return a list")
        })? {
            let parts = pair.as_slice().ok_or_else(|| {
                OdooError::internal("_mail_get_operation_for_mail_message_operation entries must be pairs")
            })?;
            let document_domain = Domain::new_internal(
                parts.first().ok_or_else(|| OdooError::internal("KeyError: 0"))?,
            )?;
            let operation_res_ids = parts
                .get(1)
                .and_then(Value::as_str)
                .ok_or_else(|| OdooError::internal("KeyError: 1"))?;
            if documents.is_empty() {
                break;
            }
            let records = documents
                .sudo(true)
                .filtered_domain(&document_domain)
                .await?
                .with_env(env.clone());
            documents = documents.difference(&records)?;
            let accessible_doc_ids = records.filtered_access(operation_res_ids).await?.int_ids()?;
            for document_id in accessible_doc_ids {
                // Python: `allowed_ids.update(doc_dict[document_id])` — a
                // missing document id is a KeyError in Python
                let message_ids = doc_dict
                    .get(&document_id)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {document_id}")))?;
                allowed_ids.extend(message_ids.iter().copied());
            }
        }
    }
    Ok(allowed_ids)
}

/// The model classes of this unit (none: the Python lines 1-97 are the module
/// preamble and the two helpers above), for `models::all()`.
pub fn defs() -> Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    use super::*;

    /// A registry with a bare `mail.message` class (no database involved: the
    /// environment uses a null cursor, whose queries succeed and return no
    /// rows).
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("mail.message", odoo_orm::model_class::ModelMeta::new("mail.message"));
        class.fields.insert("id".to_string(), FieldDef::id());
        class.fields.insert("name".to_string(), FieldDef::char("name"));
        registry.models.insert("mail.message".to_string(), Arc::new(class));
        Environment::null_cursor(Arc::new(registry))
    }

    #[test]
    fn test_constants_match_the_python_module() {
        assert_eq!(MAX_COMODELS_FOR_DOMAIN, 5);
        assert_eq!(MAX_SEARCH_LIMIT, 10_000);
        assert_eq!(MESSAGE_SEARCH_FILTERS, ["messages", "notes", "activities", "changes"]);
        assert_eq!(LOGGER_NAME, "odoo.addons.mail.models.mail_message");
    }

    #[test]
    fn test_image_dataurl_captures_the_data_uri_parts() {
        // the shapes create() extracts: prefix, payload, ending quote,
        // optional data-filename
        let caps = IMAGE_DATAURL
            .captures("<p><img src=\"data:image/png;base64,iVBORw0KGgo=\" data-filename=\"test.png\"></p>")
            .expect("a data:image uri with filename");
        assert_eq!(caps.get(1).map(|g| g.as_str()), Some("data:image/png"));
        assert_eq!(caps.get(2).map(|g| g.as_str()), Some("iVBORw0KGgo="));
        assert_eq!(caps.get(3).map(|g| g.as_str()), Some("\""));
        assert_eq!(caps.get(4).map(|g| g.as_str()), Some("test.png"));

        // without a data-filename, group 4 is None
        let caps = IMAGE_DATAURL
            .captures("src='data:image/jpeg;base64,ab12+/'")
            .expect("a data:image uri without filename");
        assert_eq!(caps.get(1).map(|g| g.as_str()), Some("data:image/jpeg"));
        assert_eq!(caps.get(2).map(|g| g.as_str()), Some("ab12+/"));
        assert_eq!(caps.get(3).map(|g| g.as_str()), Some("'"));
        assert!(caps.get(4).is_none());

        // not an embedded image: no match
        assert!(IMAGE_DATAURL.captures("src=\"https://example.org/x.png\"").is_none());
    }

    #[test]
    fn test_share_domain_shape() {
        // SHARE_DOMAIN = (message_type != 'tracking' & is_internal = False
        //                 & subtype_id.internal = False)
        let domain = share_domain();
        assert!(!domain.is_false());
        // the legacy list form: the '&'-prefixed conjunction of the three leaves
        let legacy = domain.iter_legacy();
        assert_eq!(
            legacy,
            vec![
                v!("&"),
                v!("&"),
                v!(["message_type", "!=", "tracking"]),
                v!(["is_internal", "=", false]),
                v!(["subtype_id.internal", "=", false]),
            ]
        );
    }

    #[tokio::test]
    async fn test_exists_in_cache_falls_back_on_exists() {
        let env = test_env();
        let records = env.model("mail.message").browse(vec![Id::Db(1)]);
        // reading the stored prefetchable field raises MissingError on the
        // null cursor (no row comes back): the helper catches it and falls
        // back on exists(), which finds nothing
        let existing = exists_in_cache(&records, "").await.unwrap();
        assert!(existing.is_empty());
        assert_eq!(existing.model_name(), "mail.message");
    }

    #[tokio::test]
    async fn test_find_allowed_doc_ids_skips_unknown_models() {
        let env = test_env();
        // `if doc_model not in env: continue` — an unknown model contributes
        // nothing and does not raise
        let mut model_ids = DocIdsByModel::new();
        model_ids.insert("no.such.model".to_string(), BTreeMap::from([(42_i64, vec![1_i64, 2_i64])]));
        let allowed = find_allowed_doc_ids(&env, &model_ids, "read").await.unwrap();
        assert!(allowed.is_empty());
    }

    #[test]
    fn test_defs_is_empty() {
        // the Python lines 1-97 define no model class
        assert!(defs().is_empty());
    }
}
