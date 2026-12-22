//! Port of `odoo/addons/base/wizard/base_partner_merge.py` (unit
//! base-partner-merge).
//!
//! Two transient models: the merge line (`base.partner.merge.line`) holding
//! one group of partners to merge, and the wizard
//! (`base.partner.merge.automatic.wizard`) driving the merge process. The
//! idea behind this wizard is to create a list of potential partners to
//! merge: the wizard is the object for the end-user, and the lines contain
//! the partner list to merge.
//!
//! Submodules, following the sections of the Python file:
//! - [`update`]: the "Update method" section -- `_get_fk_on`,
//!   `_has_check_or_unique_constraint`, `_update_foreign_keys_generic`,
//!   `_update_reference_fields_generic`, `_update_foreign_keys`,
//!   `_update_reference_fields`;
//! - [`merge`]: the merge itself -- `_get_summable_fields`, `_merge_values`,
//!   `_update_values`, `_merge_bank_accounts`, `_merge`,
//!   `_log_merge_operation`;
//! - [`query`]: the "Helpers" section -- `_generate_query`,
//!   `_compute_selected_groupby`, `_partner_use_in`, `_get_ordered_partner`,
//!   `_compute_models`;
//! - [`actions`]: the "Actions" section -- `default_get`, `action_skip`,
//!   `_action_next_screen`, `_process_query`, `action_start_manual_process`,
//!   `action_start_automatic_process`, `parent_migration_process_cb`,
//!   `action_update_all_process`, `action_merge`.
//!
//! Every method is registered on the model class, so overrides of the other
//! addons (`mail`, `account`, `website`, `website_slides`, `loyalty`,
//! `account_reports` ...) walk the method chain; the wizard's own methods
//! call each other through `recs.call(...)` for the same reason. Where a
//! Python parameter is a recordset, the registered method takes the ids
//! instead (`Records` cannot travel inside a `Value` -- see the status file).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::prelude::*;

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod partner_merge`, which makes implicit
// submodule resolution look next to the including file instead of next to
// this one. With the explicit paths, both the unit crate and the real crate
// (`src/wizard.rs` doing a plain `pub mod partner_merge;`) resolve the same
// files.
#[cfg(test)]
#[path = "partner_merge/tests.rs"]
mod tests;
#[path = "partner_merge/actions.rs"]
mod actions;
#[path = "partner_merge/merge.rs"]
mod merge;
#[path = "partner_merge/query.rs"]
mod query;
#[path = "partner_merge/update.rs"]
mod update;

// The method implementations of the submodules, for `methods()` below.
use actions::*;
use merge::*;
use query::*;
use update::*;

// ---------------------------------------------------------------------------
// Shared helpers of the submodules.
// ---------------------------------------------------------------------------

/// `Command.set(ids)` (orm/commands.py:118): the command triple `(6, 0, ids)`.
/// (The port's `Command` enum carries only the command code.)
pub(crate) fn command_set(ids: Vec<i64>) -> Value {
    Value::Tuple(vec![v!(6), v!(0), Value::from_vec(ids)])
}

/// `Command.link(id)` (orm/commands.py:99): the command triple `(4, id, 0)`.
pub(crate) fn command_link(id: i64) -> Value {
    Value::Tuple(vec![v!(4), v!(id), v!(0)])
}

/// Python `SQL.__eq__` against a non-SQL value (tools/sql.py:100): always
/// `False`. `_generate_query` compares `SQL.identifier(field)` against plain
/// strings, and these comparisons never match in the Python source either --
/// the `lower()` / space-removal branches are dead code there. The port keeps
/// the same comparisons instead of "fixing" them, so the generated query is
/// the one the Python server builds.
pub(crate) fn sql_eq_str(_field: &odoo_tools::sql::SQL, _name: &str) -> bool {
    false
}

/// The value of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The boolean of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_bool(ret: Ret, what: &str) -> OdooResult<bool> {
    Ok(ret_value(ret, what)?.is_truthy())
}

/// The object of a `Ret`, for the dispatched calls that return one.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret_value(ret, what)? {
        Value::Object(object) => Ok(object),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The ids of a recordset, as the `Value` a dynamic call takes for a list of
/// ids parameter (Python: `recordset.ids`).
pub(crate) fn ids_value(recs: &Records) -> OdooResult<Value> {
    Ok(Value::from_vec(recs.int_ids()?))
}

/// The id of a singleton recordset, as the `Value` a dynamic call takes for a
/// many2one parameter (Python: `record.id`).
pub(crate) fn id_value(recs: &Records) -> OdooResult<Value> {
    Ok(recs.id()?.to_value())
}

// ---------------------------------------------------------------------------
// `BasePartnerMergeLine` (base_partner_merge.py:19-27).
// ---------------------------------------------------------------------------

/// `base.partner.merge.line` (`models.TransientModel`): one group of partners
/// to merge, displayed as one line of the wizard.
pub struct BasePartnerMergeLine;

impl ModelDef for BasePartnerMergeLine {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.partner.merge.line")
            .description("Merge Partner Line")
            .order("min_id asc")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("wizard_id", "base.partner.merge.automatic.wizard").string("Wizard"),
            FieldDef::integer("min_id").string("MinID"),
            FieldDef::char("aggr_ids").string("Ids").required(true),
        ]
    }
}

// ---------------------------------------------------------------------------
// `BasePartnerMergeAutomaticWizard` (base_partner_merge.py:30-819).
// ---------------------------------------------------------------------------

/// `base.partner.merge.automatic.wizard` (`models.TransientModel`): the merge
/// partner wizard.
pub struct BasePartnerMergeAutomaticWizard;

impl ModelDef for BasePartnerMergeAutomaticWizard {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.partner.merge.automatic.wizard")
            .description("Merge Partner Wizard")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Group by
            FieldDef::boolean("group_by_email").string("Email"),
            FieldDef::boolean("group_by_name").string("Name"),
            FieldDef::boolean("group_by_is_company").string("Is Company"),
            FieldDef::boolean("group_by_vat").string("VAT"),
            FieldDef::boolean("group_by_parent_id").string("Parent Company"),
            FieldDef::selection(
                "state",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("option".to_string(), "Option".to_string()),
                    ("selection".to_string(), "Selection".to_string()),
                    ("finished".to_string(), "Finished".to_string()),
                ]),
            )
            .readonly(true)
            .required(true)
            .string("State")
            .default(v!("option")),
            FieldDef::integer("number_group").string("Group of Contacts").readonly(true),
            FieldDef::many2one("current_line_id", "base.partner.merge.line").string("Current Line"),
            FieldDef::one2many("line_ids", "base.partner.merge.line", "wizard_id").string("Lines"),
            FieldDef::many2many("partner_ids", "res.partner", "", "", "")
                .string("Contacts")
                .context(vals! {"active_test": false}),
            FieldDef::many2one("dst_partner_id", "res.partner").string("Destination Contact"),
            FieldDef::boolean("exclude_contact").string("A user associated to the contact"),
            FieldDef::boolean("exclude_journal_item").string("Journal Items associated to the contact"),
            FieldDef::integer("maximum_group").string("Maximum of Group of Contacts"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // default_get (actions.rs)
            Method::new("default_get", default_get).model(),
            // the update methods (update.rs)
            Method::new("_get_fk_on", _get_fk_on),
            Method::new("_has_check_or_unique_constraint", _has_check_or_unique_constraint),
            Method::new("_update_foreign_keys_generic", _update_foreign_keys_generic).model(),
            Method::new("_update_reference_fields_generic", _update_reference_fields_generic).model(),
            Method::new("_update_foreign_keys", _update_foreign_keys).model(),
            Method::new("_update_reference_fields", _update_reference_fields).model(),
            // the merge methods (merge.rs)
            Method::new("_get_summable_fields", _get_summable_fields),
            Method::new("_merge_values", _merge_values).model(),
            Method::new("_update_values", _update_values).model(),
            Method::new("_merge_bank_accounts", _merge_bank_accounts).model(),
            Method::new("_merge", _merge),
            Method::new("_log_merge_operation", _log_merge_operation),
            // the helpers (query.rs)
            Method::new("_generate_query", _generate_query).model(),
            Method::new("_compute_selected_groupby", _compute_selected_groupby).model(),
            Method::new("_partner_use_in", _partner_use_in).model(),
            Method::new("_get_ordered_partner", _get_ordered_partner).model(),
            Method::new("_compute_models", _compute_models),
            // the actions (actions.rs)
            Method::new("action_skip", action_skip),
            Method::new("_action_next_screen", _action_next_screen),
            Method::new("_process_query", _process_query),
            Method::new("action_start_manual_process", action_start_manual_process),
            Method::new("action_start_automatic_process", action_start_automatic_process),
            Method::new("parent_migration_process_cb", parent_migration_process_cb),
            Method::new("action_update_all_process", action_update_all_process),
            Method::new("action_merge", action_merge),
        ]
    }
}

/// The classes of this unit file, for `wizard::all()`, in the order the Python
/// file registers them.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BasePartnerMergeLine), Arc::new(BasePartnerMergeAutomaticWizard)]
}
