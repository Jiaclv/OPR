//! Port of `odoo/addons/account/models/account_bank_statement_line.py` (unit
//! account-mdl-account_bank_statement_line): `AccountBankStatementLine`
//! (`account.bank.statement.line`, the bank transactions) and the
//! `AccountMove` extension adding the reverse one2many relation
//! `statement_line_ids`.
//!
//! The method bodies live in the submodules next to this file: `computes`
//! (the compute/search/constraint methods), `crud` (the low-level methods and
//! the action methods), `helpers` (the reconciliation helpers) and `sync`
//! (the synchronization with `account.move`).

#[path = "account_bank_statement_line/computes.rs"]
mod computes;
#[path = "account_bank_statement_line/crud.rs"]
mod crud;
#[path = "account_bank_statement_line/helpers.rs"]
mod helpers;
#[path = "account_bank_statement_line/sync.rs"]
mod sync;

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers (the conventions of the dynamic calls between models).
// ---------------------------------------------------------------------------

/// `xmlrpc.client.MAXINT` (account_bank_statement_line.py:5): used to reverse
/// the sequence in the internal index (see `_compute_internal_index`).
pub(crate) const MAXINT: i64 = 2147483647;

/// The records of a `Ret`, for the dynamic calls that return a recordset.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The value of a `Ret`, for the dynamic calls that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value).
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

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, the RPC convention of the dynamic calls).
pub(crate) fn rec_ids_value_of(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// Python `.ids`: the database ids of a recordset, possibly empty (new ids
/// are skipped; the callers pass saved recordsets, as Python does).
pub(crate) fn ids_list_value_of(recs: &Records) -> Vec<Value> {
    recs.ids().iter().filter_map(|id| id.as_i64().map(Value::Int)).collect()
}

/// The id of a many2one as the `Value` a `create`/`write` vals dict carries
/// (Python `.id`: `False` when the recordset is empty).
pub(crate) fn m2o_id_value(recs: &Records) -> Value {
    match recs.ids().first() {
        Some(id) => id.to_value(),
        None => Value::Bool(false),
    }
}

/// `rec._origin.id`: the database id of a saved record, or the origin id of a
/// record under construction (`NewId.origin`); `None` when there is neither.
pub(crate) fn origin_id_of(recs: &Records) -> Option<i64> {
    match recs.ids().first() {
        Some(Id::Db(id)) => Some(*id),
        Some(Id::New(new_id)) => new_id.origin(),
        None => None,
    }
}

// ---------------------------------------------------------------------------
// `AccountBankStatementLine` (account_bank_statement_line.py:11).
// ---------------------------------------------------------------------------

/// `class AccountBankStatementLine(models.Model)` (account_bank_statement_line.py:11):
/// the bank transactions. `_name = 'account.bank.statement.line'`, with
/// `_inherits = {'account.move': 'move_id'}` — every transaction is the
/// journal entry of a statement line.
pub struct AccountBankStatementLine;

impl ModelDef for AccountBankStatementLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // the class-level `models.Index` attributes (account_bank_statement_line.py
        // :159-161), in file order; the name of the SQL object is the class
        // attribute without its leading underscore
        const CLASS_INDEXES: &[(&str, &str)] = &[
            (
                "_unreconciled_idx",
                "(journal_id, company_id, internal_index) WHERE is_reconciled IS NOT TRUE",
            ),
            ("_orphan_idx", "(journal_id, company_id, internal_index) WHERE statement_id IS NULL"),
            ("_main_idx", "(journal_id, company_id, internal_index)"),
        ];
        CLASS_INDEXES
            .iter()
            .fold(
                ModelMeta::new("account.bank.statement.line")     // _name
                    .description("Bank Transaction")               // _description
                    .order("internal_index desc")                  // _order
                    .inherits(&[("account.move", "move_id")])      // _inherits
                    .check_company_auto(true),                     // _check_company_auto
                |meta, (name, definition)| {
                    meta.index(odoo_orm::table_objects::TableObject::index(
                        name.trim_start_matches('_'),
                        *definition,
                    ))
                },
            )
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // == Business fields ==
            FieldDef::many2one("move_id", "account.move").string("Journal Entry")
                .required(true).readonly(true).ondelete("cascade").index(true)
                .check_company(true).bypass_search_access(true),
            // `inherited=True`: an `_inherits` delegated field redefined as a
            // stored related one; the port carries the definition through the
            // related/precompute/readonly parameters (no `inherited`
            // parameter on `FieldDef` — see the status file).
            FieldDef::many2one("journal_id", "account.journal").related("move_id.journal_id")
                .store(true).readonly(false).precompute(true).required(true),
            FieldDef::many2one("company_id", "res.company").related("move_id.company_id")
                .store(true).readonly(false).precompute(true).required(true),
            FieldDef::many2one("statement_id", "account.bank.statement").string("Statement")
                .index(true),
            // Payments generated during the reconciliation of this bank statement lines.
            // Python leaves `column1`/`column2` to the ORM defaults
            // (`<model table>_id` / `<comodel table>_id`, fields_relational.py:1337).
            FieldDef::many2many(
                "payment_ids",
                "account.payment",
                "account_payment_account_bank_statement_line_rel",
                "account_bank_statement_line_id",
                "account_payment_id",
            )
            .string("Auto-generated Payments"),
            // This sequence is working reversed because the default order is
            // reversed, more info in compute_internal_index
            FieldDef::integer("sequence").default(v!(1)),
            FieldDef::many2one("partner_id", "res.partner").string("Partner")
                .ondelete("restrict").check_company(true),
            // Technical field used to store the bank account number before its
            // creation, upon the line's processing
            FieldDef::char("account_number").string("Bank Account Number")
                .search("_search_account_number"),
            FieldDef::char("sanitized_account_number").string("Sanitized Bank Account Number")
                .compute("_compute_sanitized_account_number").compute_sudo(false)
                // `compute_sql='_compute_sql_sanitized_account_number'`
                // (account_bank_statement_line.py:325)
                .compute_sql("_compute_sql_sanitized_account_number"),
            // This field is used to record the third party name when importing
            // bank statement in electronic format, when the partner doesn't
            // exist yet in the database (or cannot be found).
            FieldDef::char("partner_name").index(IndexSpec::BTreeNotNull),
            // Transaction type is used in electronic format, when the type of
            // transaction is available in the imported file.
            FieldDef::char("transaction_type"),
            FieldDef::char("payment_ref").string("Label").index(IndexSpec::Trigram),
            FieldDef::many2one("currency_id", "res.currency").string("Journal Currency")
                .compute("_compute_currency_id").store(true),
            FieldDef::monetary("amount", "currency_id"),
            // Note the values of this field does not necessarily correspond to the
            // cumulated balance in the account move line. here these values
            // correspond to occurrence order (the reality) and they should match the
            // bank report but in the move lines, it corresponds to the recognition
            // order. Also, the statements act as checkpoints on this field
            FieldDef::monetary("running_balance", "currency_id").compute("_compute_running_balance"),
            FieldDef::many2one("foreign_currency_id", "res.currency").string("Foreign Currency")
                .help("The optional other currency if it is a multi-currency entry."),
            FieldDef::monetary("amount_currency", "foreign_currency_id")
                .compute("_compute_amount_currency").store(true).readonly(false)
                .string("Amount in Currency")
                .help("The amount expressed in an optional other currency if it is a multi-currency entry."),
            // == Technical fields ==
            // The amount left to be reconciled on this statement line (signed
            // according to its move lines' balance), expressed in its currency.
            // This is a technical field use to speed up the application of
            // reconciliation models.
            FieldDef::float("amount_residual").string("Residual Amount")
                .compute("_compute_is_reconciled").store(true),
            FieldDef::char("country_code").related("company_id.account_fiscal_country_id.code"),
            // Technical field used to store the internal reference of the statement
            // line for fast indexing and easier comparing of statement lines. It
            // holds the combination of the date, sequence and id of each line.
            // Without this field, the search/sorting lines would be very slow. [...]
            // This would be simply "internal index < current internal index" using
            // this field.
            FieldDef::char("internal_index").string("Internal Reference")
                .compute("_compute_internal_index").store(true),
            // Technical field indicating if the statement line is already reconciled.
            FieldDef::boolean("is_reconciled").string("Is Reconciled")
                .compute("_compute_is_reconciled").store(true),
            FieldDef::boolean("statement_complete").related("statement_id.is_complete"),
            FieldDef::boolean("statement_valid").related("statement_id.is_valid"),
            FieldDef::monetary("statement_balance_end_real", "currency_id")
                .related("statement_id.balance_end_real"),
            FieldDef::char("statement_name").string("Statement Name")
                .related("statement_id.name"),
            FieldDef::text("statement_problem_description")
                .related("statement_id.problem_description"),
            // Technical field to store details about the bank statement line
            FieldDef::json("transaction_details").readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_amount_currency", computes::_compute_amount_currency)
                .depends(&["foreign_currency_id", "date", "amount", "company_id"]),
            Method::new("_compute_currency_id", computes::_compute_currency_id)
                .depends(&["journal_id.currency_id"]),
            Method::new("_compute_running_balance", computes::_compute_running_balance),
            Method::new("_compute_internal_index", computes::_compute_internal_index)
                .depends(&["date", "sequence"]),
            Method::new("_compute_is_reconciled", computes::_compute_is_reconciled).depends(&[
                "journal_id",
                "currency_id",
                "amount",
                "foreign_currency_id",
                "amount_currency",
                "move_id.review_state",
                "move_id.line_ids.account_id",
                "move_id.line_ids.amount_currency",
                "move_id.line_ids.amount_residual_currency",
                "move_id.line_ids.currency_id",
                "move_id.line_ids.matched_debit_ids",
                "move_id.line_ids.matched_credit_ids",
            ]),
            Method::new(
                "_compute_sanitized_account_number",
                computes::_compute_sanitized_account_number,
            )
            .depends(&["account_number"]),
            Method::new(
                "_compute_sql_sanitized_account_number",
                computes::_compute_sql_sanitized_account_number,
            ),
            Method::new("_search_account_number", computes::_search_account_number),
            Method::new("_check_amounts_currencies", computes::_check_amounts_currencies)
                .constrains(&["amount", "amount_currency", "currency_id", "foreign_currency_id", "journal_id"]),
            Method::new("default_get", crud::default_get).model(),
            Method::new("new", crud::new).model(),
            Method::new("create", crud::create).create_multi(),
            Method::new("write", crud::write),
            Method::new("unlink", crud::unlink),
            Method::new("formatted_read_group", crud::formatted_read_group).model(),
            Method::new("action_undo_reconciliation", crud::action_undo_reconciliation),
            // @api.ondelete(at_uninstall=False)
            Method::new("_check_allow_unlink", crud::_check_allow_unlink).ondelete(false),
            Method::new("_find_or_create_bank_account", helpers::_find_or_create_bank_account),
            Method::new(
                "_get_default_amls_matching_domain",
                helpers::_get_default_amls_matching_domain,
            ),
            Method::new("_get_default_journal", helpers::_get_default_journal).model(),
            Method::new("_get_default_statement", helpers::_get_default_statement).model(),
            Method::new(
                "_get_statement_line_residual_amounts",
                helpers::_get_statement_line_residual_amounts,
            ),
            Method::new(
                "_get_accounting_amounts_and_currencies",
                helpers::_get_accounting_amounts_and_currencies,
            ),
            Method::new(
                "_prepare_counterpart_amounts_using_st_line_rate",
                helpers::_prepare_counterpart_amounts_using_st_line_rate,
            ),
            Method::new("_prepare_move_line_default_vals", helpers::_prepare_move_line_default_vals),
            Method::new("_seek_for_lines", helpers::_seek_for_lines),
            Method::new("_synchronize_from_moves", sync::_synchronize_from_moves),
            Method::new("_synchronize_to_moves", sync::_synchronize_to_moves),
        ]
    }
}

// ---------------------------------------------------------------------------
// `AccountMove` (account_bank_statement_line.py:896).
// ---------------------------------------------------------------------------

/// `class AccountMove(models.Model)` (account_bank_statement_line.py:896):
/// `_inherit = 'account.move'`. For optimization purpose, creating the
/// reverse relation of m2o in `_inherits` saves a lot of SQL queries.
pub struct AccountMove;

impl ModelDef for AccountMove {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["account.move"])                // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::one2many("statement_line_ids", "account.bank.statement.line", "move_id")
                .string("Statements"),
        ]
    }
}

/// The classes of this unit file, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountBankStatementLine), Arc::new(AccountMove)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    /// The pure formatting of `_compute_internal_index`
    /// (account_bank_statement_line.py:286): `date.strftime("%Y%m%d")` +
    /// `MAXINT - sequence` padded to 10 + the id padded to 10.
    fn internal_index(date: NaiveDate, sequence: i64, id: i64) -> String {
        format!(
            "{}{:0>10}{:0>10}",
            date.format("%Y%m%d"),
            MAXINT - sequence,
            id,
        )
    }

    #[test]
    fn test_internal_index_pads_the_parts() {
        // the sequence works reversed (`MAXINT - sequence`), so a higher
        // sequence gives a *lower* index for the same date, and the
        // zero-padding keeps the lexicographic order of the parts
        let date = NaiveDate::from_ymd_opt(2024, 1, 15).unwrap();
        assert_eq!(internal_index(date, 1, 42), "2024011521474836460000000042");
        assert_eq!(internal_index(date, 0, 7), "2024011521474836470000000007");
        assert_eq!(internal_index(date, 10, 100000), "2024011521474836370000100000");
        // a later date sorts before the reversed sequences of an earlier one
        let earlier = internal_index(NaiveDate::from_ymd_opt(2024, 1, 14).unwrap(), 1, 99);
        assert!(earlier < internal_index(date, 1, 42));
    }

    #[test]
    fn test_defs_lists_the_two_classes_in_python_order() {
        let defs = defs();
        assert_eq!(defs.len(), 2);
        let meta = defs[0].meta();
        assert_eq!(meta.name.as_deref(), Some("account.bank.statement.line"));
        assert_eq!(meta.description.as_deref(), Some("Bank Transaction"));
        // `_order = "internal_index desc"`
        assert_eq!(meta.order.as_deref(), Some("internal_index desc"));
        // `_inherits = {'account.move': 'move_id'}`
        assert_eq!(meta.inherits.as_slice(), &[("account.move".to_string(), "move_id".to_string())]);
        // `_check_company_auto = True`
        assert!(meta.check_company_auto.unwrap_or(false));

        let fields = defs[0].fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "move_id", "journal_id", "company_id", "statement_id", "payment_ids", "sequence",
                "partner_id", "account_number", "sanitized_account_number", "partner_name",
                "transaction_type", "payment_ref", "currency_id", "amount", "running_balance",
                "foreign_currency_id", "amount_currency", "amount_residual", "country_code",
                "internal_index", "is_reconciled", "statement_complete", "statement_valid",
                "statement_balance_end_real", "statement_name", "statement_problem_description",
                "transaction_details",
            ]
        );

        // the extension only adds the reverse one2many relation
        assert_eq!(defs[1].meta().name, None);
        assert_eq!(defs[1].meta().inherit.as_slice(), &["account.move".to_string()]);
        let move_fields = defs[1].fields();
        assert_eq!(
            move_fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            vec!["statement_line_ids"],
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = AccountBankStatementLine.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_amount_currency", "_compute_currency_id", "_compute_running_balance",
                "_compute_internal_index", "_compute_is_reconciled",
                "_compute_sanitized_account_number", "_compute_sql_sanitized_account_number",
                "_search_account_number", "_check_amounts_currencies", "default_get", "new",
                "create", "write", "unlink", "formatted_read_group", "action_undo_reconciliation",
                "_check_allow_unlink", "_find_or_create_bank_account",
                "_get_default_amls_matching_domain", "_get_default_journal",
                "_get_default_statement", "_get_statement_line_residual_amounts",
                "_get_accounting_amounts_and_currencies",
                "_prepare_counterpart_amounts_using_st_line_rate",
                "_prepare_move_line_default_vals", "_seek_for_lines", "_synchronize_from_moves",
                "_synchronize_to_moves",
            ]
        );
        // the decorators: `@api.model` / `@api.model_create_multi` /
        // `@api.ondelete(at_uninstall=False)` / `@api.constrains`
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert!(flags_of("default_get").model);
        assert!(flags_of("new").model);
        assert!(flags_of("formatted_read_group").model);
        assert!(flags_of("create").create_multi);
        // `@api.ondelete(at_uninstall=False)`
        assert_eq!(
            flags_of("_check_allow_unlink").ondelete.map(|flag| flag.at_uninstall),
            Some(false),
        );
        assert_eq!(
            flags_of("_check_amounts_currencies").constrains,
            vec!["amount", "amount_currency", "currency_id", "foreign_currency_id", "journal_id"],
        );
    }
}
