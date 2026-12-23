//! Port of `odoo/addons/web/models/models.py` lines 36-1300 (unit web-base-1):
//! `UnlinkBlockedError` and the first part of the abstract `Base` extension
//! (`_inherit = 'base'`): the `web_*` read/save/unlink entry points of the web
//! client and the `web_read_group` / `formatted_read_group` family.
//!
//! The module is split by theme:
//! - [`read`]: `web_name_search`, `web_search_read`, `web_save*`, `web_unlink`,
//!   `web_read`, `web_resequence`;
//! - [`group`]: `web_read_group`, `formatted_read_group(ing_sets)` and their
//!   helpers.
//!
//! The methods of the second part of the file (`models.py` L1300-2634) live in
//! `models/base_2.rs` (unit web-base-2); the calls reach them through the
//! method chain (`recs.call("onchange" / "_web_read_group_format", ...)`).
//!
//! STATUS: partial — the remaining gap is the error `.context` of
//! `UnlinkBlockedError` (web_unlink) and the tz-aware branch of
//! `_web_read_group_fill_temporal`: both are `todo!()` at their call site and
//! listed in `porting/status/web-base-1.md`.

#[path = "base/read.rs"]
pub mod read;
#[path = "base/group.rs"]
pub mod group;

use std::sync::Arc;

use odoo::exceptions::SqlErrorKind;
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

/// `MAX_NUMBER_OPENED_GROUPS` (models.py:31): groups opened by default by
/// `web_read_group` when `auto_unfold` is set.
pub(crate) const MAX_NUMBER_OPENED_GROUPS: i64 = 10;

/// `PENDING_ATTACHMENTS_KEY` (models.py:32): context key carrying the ids of
/// the attachments the web client uploaded before saving.
pub(crate) const PENDING_ATTACHMENTS_KEY: &str = "pending_attachment_ids";

/// `PENDING_ATTACHMENT_FIELDS_KEY` (models.py:33): context key carrying, per
/// field name, the ids of the pending attachments belonging to that field.
pub(crate) const PENDING_ATTACHMENT_FIELDS_KEY: &str = "pending_attachment_fields";

/// `regex_order` (`odoo/orm/models.py:88`), which the Python file imports from
/// `odoo.models`: one term of an order string — the field, an optional
/// property, an optional direction and NULLS placement. The ORM crate keeps
/// its copy private (`models_search.rs`), so the port repeats the constant
/// here, like the Python import would.
pub(crate) static REGEX_ORDER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"(?i)^\s*(?P<term>(?P<field>[a-z0-9_]+)(\.(?P<property>[a-z0-9_]+))?(:(?P<func>[a-z_]+))?)(\s+(?P<direction>desc|asc))?(\s+(?P<nulls>nulls[ ]first|nulls[ ]last))?\s*$")
        .expect("regex_order compiles")
});

/// `class UnlinkBlockedError(ValidationError)` (models.py:36): raised by
/// [`read::web_unlink`]. Python subclasses `ValidationError` and carries a
/// ``context`` dict whose keys (`archivable`, `model_name`, `res_model`,
/// `res_ids`, `blocked_ids`) feed the web client's
/// `UnlinkBlockedErrorDialog`; the port has a single `OdooError` enum without
/// a context slot, so `web_unlink` raises a `ValidationError` and the context
/// part is a documented gap (see the status file).
///
/// This helper builds the message of the error, like the two
/// `self.env._(...)` calls of the Python raise:
/// `"The operation cannot be completed: this record is used by {model_name}"`.
pub(crate) fn unlink_blocked_error_message(blocking_model_name: &str) -> String {
    format!(
        "The operation cannot be completed: this record is used by {}",
        blocking_model_name,
    )
}

/// The `psycopg2.errors.RestrictViolation` and
/// `psycopg2.errors.ForeignKeyViolation` pair caught by `web_unlink`.
/// `SqlErrorKind` has no `RestrictViolation` member, so the SQLSTATE class is
/// matched directly: `23001` = `restrict_violation`,
/// `23503` = `foreign_key_violation`.
pub(crate) fn is_blocking_violation(err: &OdooError) -> bool {
    match err {
        OdooError::Sql(e) => e.kind == SqlErrorKind::ForeignKeyViolation || e.code == "23001",
        _ => false,
    }
}

/// `fields.Date.to_date(value)` (`orm/fields_temporal.py:159`) for a string:
/// truncate to the date length and parse `%Y-%m-%d`.
pub(crate) fn date_to_date(value: &str) -> OdooResult<chrono::NaiveDate> {
    let trimmed: String = value.chars().take(10).collect();
    odoo::value::parse_date(&trimmed)
        .ok_or_else(|| OdooError::internal(format!("Invalid date value {value:?}")))
}

/// A canonical key for the id values that key the maps of `web_read` (Python
/// dicts keyed by `vals['id']`): an int, a new id (equal to the new ids with
/// the same origin or ref, like Python's `NewId.__eq__`; bare new ids are
/// compared by identity, i.e. their uuid), or the falsy id.
pub(crate) fn id_key(value: &Value) -> String {
    if let Some(new_id) = odoo_orm::identifiers::NewId::from_value(value) {
        return match (new_id.origin(), new_id.ref_()) {
            (Some(origin), _) => format!("new-id:{origin}"),
            (None, Some(ref_)) => format!("new-ref:{ref_}"),
            (None, None) => format!(
                "new-uuid:{}",
                value.get(odoo_orm::identifiers::NEW_ID_KEY)
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
        };
    }
    value.to_json().to_string()
}

/// The raw groupby value of a formatted group (`groupby_value[0] if
/// isinstance(groupby_value, tuple) else groupby_value`, models.py:904): a
/// relational/date groupby value is a `(value, label)` pair.
pub(crate) fn raw_groupby_value(groupby_value: &Value) -> &Value {
    match groupby_value {
        Value::Tuple(items) | Value::Array(items) => items.first().unwrap_or(&Value::Null),
        value => value,
    }
}

/// `Base(models.AbstractModel)` (models.py:43): a pure extension of `base`.
/// The second part of the extension (`models.py` L1300-2634) is registered by
/// unit web-base-2 with its own `ModelMeta::extending(&["base"])`.
pub struct Base;

impl ModelDef for Base {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'base'` — a pure extension, no fields of its own.
        ModelMeta::extending(&["base"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("web_name_search", read::web_name_search).model().readonly(),
            Method::new("web_search_read", read::web_search_read).model().readonly(),
            Method::new("_format_web_search_read_results", read::_format_web_search_read_results),
            Method::new("web_save", read::web_save),
            Method::new("web_save_offline", read::web_save_offline),
            Method::new("web_save_multi", read::web_save_multi),
            Method::new("web_unlink", read::web_unlink),
            Method::new("web_read", read::web_read).readonly(),
            Method::new("web_resequence", read::web_resequence),
            Method::new("web_read_group", group::web_read_group).model().readonly(),
            Method::new("_formatted_read_group_with_length", group::_formatted_read_group_with_length),
            Method::new("_add_groupby_values", group::_add_groupby_values),
            Method::new("_get_read_group_order", group::_get_read_group_order),
            Method::new("_open_groups", group::_open_groups),
            Method::new("formatted_read_grouping_sets", group::formatted_read_grouping_sets).model().readonly(),
            Method::new("formatted_read_group", group::formatted_read_group).model().readonly(),
            Method::new("_web_read_group_field_expand", group::_web_read_group_field_expand),
            Method::new("_web_read_group_fill_temporal", group::_web_read_group_fill_temporal).model(),
        ]
    }
}

/// The classes of this unit file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(Base)]
}
