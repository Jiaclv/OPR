//! Port of `odoo/addons/account/models/account_move.py` lines 3082-4572 (unit
//! account-mdl-account_move_4): the `_inherit = 'account.move'` part of
//! `AccountMove` whose `def`s lie in this range — the catalog methods, the
//! early payment discount helper, the business-models synchronization and the
//! dynamic lines (the `@contextmanager` sync stack), the low-level CRUD
//! overrides (`read`, `search_read`, `copy`, `create`, `write`, `unlink`,
//! `onchange`...), the tax cash basis collector, the sequence-mixin overrides
//! and the payment reference methods.
//!
//! The definition of `account.move` (its fields and the methods whose `def`
//! is before line 3082) is ported by units account-mdl-account_move_2/3 in
//! `account_move_2.rs` / `account_move_3.rs`; the later ranges by units
//! account-mdl-account_move_5..7. `AccountMove4` below is a pure `_inherit`
//! extension registering only the methods of this range.
//!
//! The range has seven `@contextmanager` methods. The enter/yield/exit
//! protocol has no representation in the `method!` calling convention (a
//! `yield` cannot cross a dynamic `call`), so each is registered with a
//! `todo!()` body and its logic lives in a closure-taking `*_impl` function
//! of the sync submodules — the `__enter__`/`__exit__` idiom of
//! docs/PORTING_GUIDE.md §1. The `container` dicts of the Python code
//! (`{'records': self}`, whose `'records'` entry the bodies may reassign) are
//! shared mutable recordsets ([`SyncContainer`]), so the post-yield parts see
//! what the body wrote.

#[path = "account_move_4/catalog.rs"]
pub mod catalog;
#[path = "account_move_4/sync_rounding.rs"]
pub mod sync_rounding;
#[path = "account_move_4/sync_stack.rs"]
pub mod sync_stack;
#[path = "account_move_4/sync_tax.rs"]
pub mod sync_tax;
#[path = "account_move_4/sync_dynamic_line.rs"]
pub mod sync_dynamic_line;
#[path = "account_move_4/crud.rs"]
pub mod crud;
#[path = "account_move_4/write.rs"]
pub mod write;
#[path = "account_move_4/reconcile.rs"]
pub mod reconcile;
#[path = "account_move_4/sequence.rs"]
pub mod sequence;
#[path = "account_move_4/reference.rs"]
pub mod reference;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// The shared, mutable `container` of the Python synchronization methods:
/// `container = {'records': self}` and a body may reassign
/// `container['records']` (account_move.py:4031). The port shares an owned
/// recordset behind a mutex; the context managers clone it out under the lock
/// and never hold the guard across an `await`.
pub type SyncContainer = Arc<std::sync::Mutex<Records>>;

/// The three filtered recordsets `_get_sync_stack` builds
/// (`tax_container`, `invoice_container`, `misc_container`), shared the same
/// way as [`SyncContainer`] (account_move.py:3826).
#[derive(Clone)]
pub struct SyncContainers {
    /// `tax_container`: the invoice-like moves and the journal entries in
    /// "auto tax mode".
    pub tax: SyncContainer,
    /// `invoice_container`: the invoice-like moves.
    pub invoice: SyncContainer,
    /// `misc_container`: the journal entries that are not cash-basis origins.
    pub misc: SyncContainer,
}

impl SyncContainers {
    /// The three empty containers of `_get_sync_stack`
    /// (`tax_container, invoice_container, misc_container = ({} for _ in range(3))`).
    pub fn empty(recs: &Records) -> SyncContainers {
        SyncContainers {
            tax: Arc::new(std::sync::Mutex::new(recs.browse(()))),
            invoice: Arc::new(std::sync::Mutex::new(recs.browse(()))),
            misc: Arc::new(std::sync::Mutex::new(recs.browse(()))),
        }
    }
}

/// `container['records']`: clone the records out of the container (the guard
/// is dropped before any `await`).
pub(crate) fn container_records(container: &SyncContainer) -> Records {
    container.lock().expect("container lock").clone()
}

/// `container['records'] = records` (account_move.py:4031).
pub(crate) fn set_container_records(container: &SyncContainer, records: Records) {
    *container.lock().expect("container lock") = records;
}

/// The value of a `Ret`, for the dynamic calls that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset of a `Ret`, for the dynamic calls that return one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The ids of a recordset as the `Value` a dynamic call carries (the RPC
/// convention of the sibling units): an empty recordset gives `False`.
pub(crate) fn rec_ids_value_of(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ))
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict carries
/// (Python `.id`: `False` when the recordset is empty — the port writes
/// `False` where Python would read `None` on an empty recordset).
pub(crate) fn m2o_id_of(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value), as `browse` input.
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// `rec._origin.id`: the database id of a saved record, or the origin id of a
/// record under construction (`NewId.origin`); `None` when there is neither.
/// Only reachable once the integrator wires the sync context managers.
#[allow(dead_code)]
pub(crate) fn origin_id_of(recs: &Records) -> Option<i64> {
    match recs.ids().first() {
        Some(Id::Db(id)) => Some(*id),
        Some(Id::New(new_id)) => new_id.origin(),
        None => None,
    }
}

/// `field._description_string(env)` (fields.py): the label of a field. The
/// port has no translation layer here: the `string` of the field, else the
/// capitalized field name like Python's fallback.
pub(crate) fn field_description_string(field: &odoo_orm::fields::FieldDef) -> String {
    match &field.string {
        Some(string) => string.clone(),
        None => {
            let mut chars = field.name.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

/// `class AccountMove(models.Model)` — the part ported by this unit
/// (`account_move.py` lines 3082-4572). A pure `_inherit` extension: the
/// model definition (fields and the earlier methods) is registered by units
/// account-mdl-account_move_2/3 in `account_move_2.rs` / `account_move_3.rs`.
pub struct AccountMove4;

impl ModelDef for AccountMove4 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["account.move"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // == CATALOG ==
            Method::new(
                "_get_action_add_from_catalog_extra_context",
                catalog::_get_action_add_from_catalog_extra_context,
            ),
            Method::new("_get_catalog_currency", catalog::_get_catalog_currency),
            Method::new("_get_product_catalog_domain", catalog::_get_product_catalog_domain),
            Method::new("_is_readonly", catalog::_is_readonly),
            Method::new("_get_product_price_type", catalog::_get_product_price_type),
            Method::new("_has_sections", catalog::_has_sections),
            // == EARLY PAYMENT DISCOUNT ==
            Method::new(
                "_is_eligible_for_early_payment_discount",
                catalog::_is_eligible_for_early_payment_discount,
            ),
            Method::new("_early_payment_discount_move_types", catalog::_early_payment_discount_move_types),
            // == BUSINESS MODELS SYNCHRONIZATION ==
            Method::new("_synchronize_business_models", sync_rounding::_synchronize_business_models),
            // == DYNAMIC LINES ==
            Method::new("_recompute_cash_rounding_lines", sync_rounding::_recompute_cash_rounding_lines),
            Method::new("_get_automatic_balancing_account", sync_rounding::_get_automatic_balancing_account),
            // `@contextmanager` methods: the enter/yield/exit protocol has no
            // representation in the `method!` calling convention; the bodies
            // are `todo!()` and the ported logic lives in the closure-taking
            // `*_impl` functions (the in-unit callers use those).
            Method::new("_sync_unbalanced_lines", sync_stack::_sync_unbalanced_lines),
            Method::new("_sync_rounding_lines", sync_stack::_sync_rounding_lines),
            Method::new("_sync_dynamic_line_needed_values", sync_stack::_sync_dynamic_line_needed_values).model(),
            Method::new("_sync_tax_lines", sync_tax::_sync_tax_lines),
            Method::new("_sync_non_deductible_base_lines", sync_tax::_sync_non_deductible_base_lines),
            Method::new("_sync_dynamic_line", sync_dynamic_line::_sync_dynamic_line),
            Method::new("_sync_invoice", sync_dynamic_line::_sync_invoice),
            Method::new("_get_sync_stack", sync_stack::_get_sync_stack),
            Method::new("_sync_dynamic_lines", sync_stack::_sync_dynamic_lines),
            // == LOW-LEVEL METHODS ==
            Method::new("_get_default_read_fields", crud::_get_default_read_fields).model(),
            Method::new("read", crud::read),
            Method::new("search_read", crud::search_read).model(),
            Method::new("copy_data", crud::copy_data),
            Method::new("copy", crud::copy),
            Method::new("_get_copy_message_content", crud::_get_copy_message_content),
            Method::new("_get_review_state_access_groups", write::_get_review_state_access_groups),
            Method::new("_check_review_state_access", write::_check_review_state_access),
            Method::new("_check_user_access", write::_check_user_access),
            Method::new("_sanitize_vals", write::_sanitize_vals),
            Method::new("_stolen_move", write::_stolen_move),
            Method::new("_get_protected_vals", write::_get_protected_vals),
            Method::new("create", write::create).create_multi(),
            Method::new("write", write::write),
            Method::new("check_move_sequence_chain", crud::check_move_sequence_chain),
            Method::new("_set_links_to_new_tab", crud::_set_links_to_new_tab).model(),
            Method::new("_get_unlink_logger_message", crud::_get_unlink_logger_message),
            // `@api.ondelete(at_uninstall=False)`
            Method::new("_unlink_forbid_parts_of_chain", crud::_unlink_forbid_parts_of_chain).ondelete(false),
            Method::new("_unlink_account_audit_trail_except_once_post", crud::_unlink_account_audit_trail_except_once_post)
                .ondelete(false),
            Method::new("unlink", crud::unlink),
            Method::new("_flush", crud::_flush),
            Method::new("_compute_display_name", crud::_compute_display_name)
                .depends(&["partner_id", "date", "state", "move_type"])
                .depends_context(&["input_full_display_name"]),
            Method::new("onchange", crud::onchange),
            // == RECONCILIATION METHODS ==
            Method::new("_collect_tax_cash_basis_values", reconcile::_collect_tax_cash_basis_values),
            // == SEQUENCE MIXIN ==
            Method::new("_must_check_constrains_date_sequence", sequence::_must_check_constrains_date_sequence),
            Method::new("_get_last_sequence_domain", sequence::_get_last_sequence_domain),
            Method::new("_get_sequence_date_info", sequence::_get_sequence_date_info),
            Method::new("_get_starting_sequence", sequence::_get_starting_sequence),
            Method::new("_get_sequence_date_range", sequence::_get_sequence_date_range),
            // the class attribute / `@property` overrides of sequence.mixin
            // (account_move.py:89-111)
            Method::new("_sequence_index", sequence::_sequence_index),
            Method::new("_sequence_monthly_regex", sequence::_sequence_monthly_regex),
            Method::new("_sequence_yearly_regex", sequence::_sequence_yearly_regex),
            Method::new("_sequence_year_range_regex", sequence::_sequence_year_range_regex),
            Method::new("_sequence_fixed_regex", sequence::_sequence_fixed_regex),
            Method::new("_sequence_year_range_monthly_regex", sequence::_sequence_year_range_monthly_regex),
            // == PAYMENT REFERENCE ==
            Method::new("_get_invoice_reference_euro_invoice", reference::_get_invoice_reference_euro_invoice),
            Method::new("_get_invoice_reference_euro_partner", reference::_get_invoice_reference_euro_partner),
            Method::new("_get_invoice_reference_number_invoice", reference::_get_invoice_reference_number_invoice),
            Method::new("_get_invoice_reference_number_partner", reference::_get_invoice_reference_number_partner),
            Method::new("_get_invoice_reference_odoo_invoice", reference::_get_invoice_reference_odoo_invoice),
            Method::new("_get_invoice_reference_odoo_partner", reference::_get_invoice_reference_odoo_partner),
            Method::new("_get_invoice_computed_reference", reference::_get_invoice_computed_reference),
        ]
    }
}

/// The model classes of this unit, for `models::all()`: the pure
/// `account.move` extension of lines 3082-4572.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMove4)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::registry::Registry;

    /// A minimal `account.move` / `account.move.line` registry for the pure
    /// logic of the unit (no database involved).
    pub(crate) fn test_env() -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut move_class = odoo_orm::model_class::ModelClass::new(
            "account.move",
            odoo_orm::model_class::ModelMeta::new("account.move"),
        );
        move_class.fields.insert("id".to_string(), FieldDef::id());
        registry.models.insert("account.move".to_string(), Arc::new(move_class));
        let mut line_class = odoo_orm::model_class::ModelClass::new(
            "account.move.line",
            odoo_orm::model_class::ModelMeta::new("account.move.line"),
        );
        line_class.fields.insert("id".to_string(), FieldDef::id());
        line_class
            .fields
            .insert("balance".to_string(), FieldDef::monetary("balance", "currency_id"));
        line_class.fields.insert("name".to_string(), FieldDef::char("name"));
        registry.models.insert("account.move.line".to_string(), Arc::new(line_class));
        Environment::detached(Arc::new(registry))
    }

    #[test]
    fn test_defs_is_the_pure_extension_of_account_move() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        // `_inherit = 'account.move'` without `_name`: a pure extension
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit.as_slice(), &["account.move".to_string()]);
    }

    #[test]
    fn test_methods_match_the_python_definitions_of_the_range() {
        // every `def` of account_move.py L3082-4572, in file order
        let methods = AccountMove4.methods();
        let names: Vec<&str> = methods.iter().map(|method| method.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_action_add_from_catalog_extra_context",
                "_get_catalog_currency",
                "_get_product_catalog_domain",
                "_is_readonly",
                "_get_product_price_type",
                "_has_sections",
                "_is_eligible_for_early_payment_discount",
                "_early_payment_discount_move_types",
                "_synchronize_business_models",
                "_recompute_cash_rounding_lines",
                "_get_automatic_balancing_account",
                "_sync_unbalanced_lines",
                "_sync_rounding_lines",
                "_sync_dynamic_line_needed_values",
                "_sync_tax_lines",
                "_sync_non_deductible_base_lines",
                "_sync_dynamic_line",
                "_sync_invoice",
                "_get_sync_stack",
                "_sync_dynamic_lines",
                "_get_default_read_fields",
                "read",
                "search_read",
                "copy_data",
                "copy",
                "_get_copy_message_content",
                "_get_review_state_access_groups",
                "_check_review_state_access",
                "_check_user_access",
                "_sanitize_vals",
                "_stolen_move",
                "_get_protected_vals",
                "create",
                "write",
                "check_move_sequence_chain",
                "_set_links_to_new_tab",
                "_get_unlink_logger_message",
                "_unlink_forbid_parts_of_chain",
                "_unlink_account_audit_trail_except_once_post",
                "unlink",
                "_flush",
                "_compute_display_name",
                "onchange",
                "_collect_tax_cash_basis_values",
                "_must_check_constrains_date_sequence",
                "_get_last_sequence_domain",
                "_get_sequence_date_info",
                "_get_starting_sequence",
                "_get_sequence_date_range",
                // the class attribute / `@property` overrides of sequence.mixin
                // (account_move.py:89-111, added at the integration)
                "_sequence_index",
                "_sequence_monthly_regex",
                "_sequence_yearly_regex",
                "_sequence_year_range_regex",
                "_sequence_fixed_regex",
                "_sequence_year_range_monthly_regex",
                "_get_invoice_reference_euro_invoice",
                "_get_invoice_reference_euro_partner",
                "_get_invoice_reference_number_invoice",
                "_get_invoice_reference_number_partner",
                "_get_invoice_reference_odoo_invoice",
                "_get_invoice_reference_odoo_partner",
                "_get_invoice_computed_reference",
            ]
        );
        // the decorators: `@api.model`, `@api.model_create_multi`,
        // `@api.ondelete(at_uninstall=False)` and the depends of
        // `_compute_display_name`
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        assert!(flags_of("_get_default_read_fields").model);
        assert!(flags_of("search_read").model);
        assert!(flags_of("_set_links_to_new_tab").model);
        assert!(flags_of("create").create_multi);
        assert_eq!(
            flags_of("_unlink_forbid_parts_of_chain").ondelete.map(|flag| flag.at_uninstall),
            Some(false)
        );
        assert_eq!(
            flags_of("_unlink_account_audit_trail_except_once_post").ondelete.map(|flag| flag.at_uninstall),
            Some(false)
        );
        assert_eq!(
            flags_of("_compute_display_name").depends,
            vec!["partner_id", "date", "state", "move_type"]
        );
        assert_eq!(flags_of("_compute_display_name").depends_context, vec!["input_full_display_name"]);
    }

    #[test]
    fn test_ids_of_value_roundtrip() {
        // the shapes the dynamic calls carry: one id, a list of ids, falsy
        assert_eq!(ids_of_value(&Value::Int(3)), vec![Id::Db(3)]);
        assert_eq!(
            ids_of_value(&Value::from_vec([Value::Int(1), Value::Int(2)])),
            vec![Id::Db(1), Id::Db(2)]
        );
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        assert!(ids_of_value(&Value::Null).is_empty());
    }

    #[test]
    fn test_m2o_id_of_and_rec_ids_value_of() {
        let env = test_env();
        let moves = env.model("account.move").browse(vec![Id::Db(7), Id::Db(9)]);
        assert_eq!(m2o_id_of(&moves), Value::Int(7));
        assert_eq!(rec_ids_value_of(&moves).unwrap(), Value::from_vec([Value::Int(7), Value::Int(9)]));
        // an empty recordset gives `False`, like Python's `.id` on nothing
        let empty = env.model("account.move");
        assert_eq!(m2o_id_of(&empty), Value::Bool(false));
        assert_eq!(rec_ids_value_of(&empty).unwrap(), Value::Bool(false));
    }

    #[test]
    fn test_field_description_string() {
        // the `string` of the field, else the capitalized name like
        // `_description_string`'s fallback
        assert_eq!(field_description_string(&FieldDef::char("name").string("Name")), "Name");
        assert_eq!(field_description_string(&FieldDef::char("move_type")), "Move_type");
    }
}
