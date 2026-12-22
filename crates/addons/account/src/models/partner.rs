//! Port of `odoo/addons/account/models/partner.py` (unit account-mdl-partner).
//!
//! Three classes, in the order of the Python file:
//! - [`AccountFiscalPosition`] (`account.fiscal.position`), the fiscal
//!   positions and their tax / account mappings;
//! - [`AccountFiscalPositionAccount`] (`account.fiscal.position.account`),
//!   the account-mapping lines;
//! - the `_inherit = 'res.partner'` extension carrying the accounting fields
//!   of a partner (credit / debit, the `property_*` company-dependent fields,
//!   the EDI format, the supplier / customer ranks, ...).
//!
//! The method bodies live in the submodules next to this file: `fiscal_position`
//! (the methods of the fiscal positions), `computes` (the compute methods of
//! the partner extension), `methods` (write / create / rank / actions) and
//! `edi` (the `_import_retrieve_customer*` family). Shared helpers and the
//! module constants transcribed from other units sit in this entry file.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod partner`, which makes implicit
// submodule resolution look next to the including file instead of next to this
// one. With the explicit paths both the unit crate and the real crate
// (`src/models.rs` doing a plain `pub mod partner;`) resolve the same files.
#[path = "partner/fiscal_position.rs"]
pub mod fiscal_position;
#[path = "partner/computes.rs"]
pub mod computes;
#[path = "partner/methods.rs"]
pub mod methods;
#[path = "partner/edi.rs"]
pub mod edi;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DefaultFn, FieldArgs, FieldDef, SelectionSpec};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Helpers shared by the submodules: the dynamic-call plumbing (a recordset
// travels through a dynamic call as ids, contract §13).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `float(value)`: the f64 of a field value (`None` is a `TypeError` in
/// Python; `?` may not convert an `Option` in a method body).
pub(crate) fn f64_of(value: &Value, what: &str) -> OdooResult<f64> {
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not a float")))
}

/// `int(value)`: the i64 of a field value (`None` is a `TypeError` in
/// Python; `?` may not convert an `Option` in a method body).
pub(crate) fn i64_of(value: &Value, what: &str) -> OdooResult<i64> {
    value
        .to_i64()
        .ok_or_else(|| OdooError::internal(format!("{what} is not an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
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
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The ids of a recordset as the list of int `Value`s a domain leaf or an SQL
/// parameter carries.
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The recordset a dynamic-call value stands for (ids read back on the given
/// comodel, the RPC shape of a recordset; a falsy value gives an empty one).
pub(crate) fn recs_of_value(value: &Value, model: &Records, comodel: &str) -> Records {
    model.env().model(comodel).browse(ids_of_value(value))
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The dict a dynamic call returned.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// `await call` + [`ret_object`].
pub(crate) async fn call_object(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Object> {
    ret_object(recs.call(method, args, kwargs).await?, method)
}

// ---------------------------------------------------------------------------
// Module constants (partner.py:14-30)
// ---------------------------------------------------------------------------

// Module constants of other units used by this file. They belong to
// `account_move.rs` (unit account-mdl-account_move) and to the base
// `res_partner_2` unit; units cannot reference each other, so this unit keeps
// local transcriptions.
// INTEGRATION: point these back to `account_move::BYPASS_LOCK_CHECK` and the
// base `_ref_vat` once the units are merged.

/// `BYPASS_LOCK_CHECK = object()` (account_move.py:78): the sentinel the
/// writers put in the context to skip the fiscal lock-date checks. Python
/// compares it by identity; the port uses this marker value compared with
/// Python equality (the convention of the committed `account_move.rs`).
#[allow(non_snake_case)]
pub fn BYPASS_LOCK_CHECK() -> Value {
    v!("BYPASS_LOCK_CHECK")
}

/// `_ref_vat` (base res_partner.py:62): one example VAT number per country
/// code, used by `_compute_partner_vat_placeholder`. The `_lt` lazy
/// translations are kept as their English source text (the convention of the
/// base `res_partner_2` unit).
pub(crate) fn ref_vat(country_code: &str) -> Option<&'static str> {
    match country_code {
        "al" => Some("ALJ91402501L"),
        "ar" => Some("20055361682"),
        "at" => Some("ATU12345675"),
        "au" => Some("83 914 571 673"),
        "be" => Some("BE0477472701"),
        "bg" => Some("BG1234567892"),
        "br" => Some("either 11 digits for CPF or 14 characters for CNPJ"),
        "ca" => Some("123456782 or 123456782RT0001"),
        "cr" => Some("3101012009"),
        "ch" => Some("CHE-123.456.788 TVA or CHE-123.456.788 MWST or CHE-123.456.788 IVA"),
        "cl" => Some("76086428-5"),
        "co" => Some("213123432-1"),
        "cy" => Some("CY10259033P"),
        "cz" => Some("CZ12345679"),
        "de" => Some("DE123456788 or 12/345/67890"),
        "dk" => Some("DK12345674"),
        "do" => Some("1-01-85004-3 or 101850043"),
        "ec" => Some("1792060346001 or 1792060346"),
        "ee" => Some("EE123456780"),
        "es" => Some("ESA12345674"),
        "fi" => Some("FI12345671"),
        "fr" => Some("FR23334175221"),
        "gb" => Some("GB123456782 or XI123456782"),
        "gr" => Some("EL123456783"),
        "hu" => Some("HU12345676 or 12345678-1-11 or 8071592153"),
        "hr" => Some("HR01234567896"),
        "id" => Some("1234567890123456"),
        "ie" => Some("IE1234567FA"),
        "il" => Some("XXXXXXXXX [9 digits] and it should respect the Luhn algorithm checksum"),
        "in" => Some("12AAAAA1234AAZA"),
        "is" => Some("IS062199"),
        "it" => Some("IT12345670017"),
        "jp" => Some("T7000012050002"),
        "kr" => Some("123-45-67890 or 1234567890"),
        "lt" => Some("LT123456715"),
        "lu" => Some("LU12345613"),
        "lv" => Some("LV41234567891"),
        "ma" => Some("12345678"),
        "mc" => Some("FR53000004605"),
        "me" => Some("ME02655284"),
        "mt" => Some("MT12345634"),
        "mx" => Some("GODE561231GR8"),
        "nl" => Some("NL123456782B90"),
        "no" => Some("NO123456785"),
        "nz" => Some("49-098-576 or 49098576"),
        "pe" => Some("10XXXXXXXXY or 20XXXXXXXXY or 15XXXXXXXXY or 16XXXXXXXXY or 17XXXXXXXXY"),
        "ph" => Some("123-456-789-123"),
        "pk" => Some("1234567 or B594380 or 1234567-8 or 12345-1234567-8"),
        "pl" => Some("PL1234567883"),
        "pt" => Some("PT123456789"),
        "ro" => Some("RO1234567897 or 8001011234567 or 9000123456789"),
        "rs" => Some("RS101134702"),
        "ru" => Some("123456789047"),
        "se" => Some("SE123456789701"),
        "si" => Some("SI12345679"),
        "sk" => Some("SK2022749619"),
        "sm" => Some("SM24165"),
        "th" => Some("0123456789016 or 1234545678781 [13 digits]"),
        "tr" => Some("11111111111 (NIN) or 2222222222 (VKN)"),
        "ua" => Some("12345678 or UA12345678 (EDRPOU), 1234567890 (RNOPP) or 123456789012 (IPN)"),
        "uy" => Some("Example: '219999830019' (format: 12 digits, all numbers, valid check digit)"),
        "uz" => Some("123456789 (TIN) or 12345678901234 (PINFL)"),
        "ve" => Some("V-12345678-1, V123456781, V-12.345.678-1"),
        "xi" => Some("XI123456782"),
        "sa" => Some("310175397400003 [Fifteen digits, first and last digits should be \"3\"]"),
        _ => None,
    }
}

/// `SQL_OPERATORS` (partner.py:24): the comparison operators
/// `_asset_difference_search` accepts, as SQL fragments.
pub(crate) fn sql_operator(operator: &str) -> Option<odoo_tools::sql::SQL> {
    match operator {
        "<" => odoo_tools::sql::SQL::new("<").ok(),
        "=" => odoo_tools::sql::SQL::new("=").ok(),
        ">" => odoo_tools::sql::SQL::new(">").ok(),
        ">=" => odoo_tools::sql::SQL::new(">=").ok(),
        "<=" => odoo_tools::sql::SQL::new("<=").ok(),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// `AccountFiscalPosition` (partner.py:33).
// ---------------------------------------------------------------------------

/// `class AccountFiscalPosition(models.Model)` (partner.py:33): the fiscal
/// positions (`_name = 'account.fiscal.position'`), mapping taxes and
/// accounts of invoices.
pub struct AccountFiscalPosition;

impl ModelDef for AccountFiscalPosition {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.fiscal.position") // _name
            .description("Fiscal Position")       // _description
            .order("sequence, id")                // _order
            .check_company_auto(true)             // _check_company_auto
        // `_check_company_domain = models.check_company_domain_parent_of`
        // restates the BaseModel default; the port's `_check_company`
        // already behaves that way (see the status file).
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Default to 0 rather than NULL: NULL sorts last in the list while
            // being ranked first in _get_fiscal_position, 0 is consistent in both.
            FieldDef::integer("sequence").default(v!(0)),
            FieldDef::char("name").string("Fiscal Position").required(true).translate(true),
            FieldDef::boolean("active").default(v!(true)).help(
                "By unchecking the active field, you may hide a fiscal position without deleting it.",
            ),
            // default=lambda self: self.env.company — the port's default
            // returns the company id (contract §13)
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .required(true)
                .readonly(true)
                .index(true)
                .default(default_company_id()),
            FieldDef::one2many("account_ids", "account.fiscal.position.account", "position_id")
                .string("Account Mapping")
                .copy(true),
            FieldDef::json("account_map").compute("_compute_account_map"),
            FieldDef::many2many(
                "tax_ids",
                "account.tax",
                "account_fiscal_position_account_tax_rel",
                "account_fiscal_position_id",
                "account_tax_id",
            )
            .string("Taxes"),
            FieldDef::json("tax_map").compute("_compute_tax_map"),
            FieldDef::html("note").string("Notes").translate(true).help(
                "Legal mentions that have to be printed on the invoices.",
            ),
            FieldDef::boolean("auto_apply").string("Detect Automatically").help(
                "Apply tax & account mappings on invoices automatically if the matching criterias (Tax ID/Country) are met.",
            ),
            FieldDef::boolean("vat_required").string("Tax ID required").help(
                "Apply only if partner has a Tax ID.",
            ),
            // no comodel_name: inferred from the related field (partner.py:63)
            related_many2one_without_comodel("company_country_id")
                .string("Company Country")
                .related("company_id.account_fiscal_country_id"),
            FieldDef::char("fiscal_country_codes")
                .string("Company Fiscal Country Code")
                .related("company_country_id.code"),
            FieldDef::many2one("country_id", "res.country")
                .string("Country")
                .inverse("_inverse_foreign_vat")
                .help("Apply only if delivery country matches."),
            FieldDef::boolean("is_domestic").compute("_compute_is_domestic").store(true),
            FieldDef::many2one("country_group_id", "res.country.group")
                .string("Country Group")
                .inverse("_inverse_foreign_vat")
                .help("Apply only if delivery country matches the group."),
            // implicit relation table (auto-generated)
            FieldDef::many2many("state_ids", "res.country.state", "", "", "").string("Federal States"),
            FieldDef::char("zip_from").string("Zip Range From"),
            FieldDef::char("zip_to").string("Zip Range To"),
            // To be used in hiding the 'Federal States' field ('attrs' in view
            // side) when selected 'Country' has 0 states.
            FieldDef::integer("states_count").compute("_compute_states_count"),
            FieldDef::char("foreign_vat")
                .string("Foreign Tax ID")
                .inverse("_inverse_foreign_vat")
                .help(
                    "The tax ID of your company in the region mapped by this fiscal position.",
                ),
            // Technical field used to display a banner on top of foreign vat
            // fiscal positions, in order to ease the instantiation of foreign
            // taxes when possible.
            FieldDef::selection(
                "foreign_vat_header_mode",
                SelectionSpec::Static(vec![
                    ("templates_found".into(), "Templates Found".into()),
                    ("no_template".into(), "No Template".into()),
                ]),
            )
            .compute("_compute_foreign_vat_header_mode"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('company_id.domestic_fiscal_position_id')
            Method::new("_compute_is_domestic", fiscal_position::_compute_is_domestic)
                .depends(&["company_id.domestic_fiscal_position_id"]),
            Method::new("_compute_states_count", fiscal_position::_compute_states_count),
            // @api.depends('foreign_vat', 'country_id')
            Method::new("_compute_foreign_vat_header_mode", fiscal_position::_compute_foreign_vat_header_mode)
                .depends(&["foreign_vat", "country_id"]),
            // @api.depends('tax_ids')
            Method::new("_compute_tax_map", fiscal_position::_compute_tax_map).depends(&["tax_ids"]),
            // @api.depends('account_ids.account_src_id', 'account_ids.account_dest_id')
            Method::new("_compute_account_map", fiscal_position::_compute_account_map)
                .depends(&["account_ids.account_src_id", "account_ids.account_dest_id"]),
            // @api.constrains('zip_from', 'zip_to')
            Method::new("_check_zip", fiscal_position::_check_zip).constrains(&["zip_from", "zip_to"]),
            // @api.constrains('country_id', 'country_group_id', 'state_ids', 'foreign_vat')
            Method::new("_validate_foreign_vat_country", fiscal_position::_validate_foreign_vat_country)
                .constrains(&["country_id", "country_group_id", "state_ids", "foreign_vat"]),
            // @api.onchange('country_id', 'foreign_vat')
            Method::new("_onchange_foreign_vat", fiscal_position::_onchange_foreign_vat)
                .onchange(&["country_id", "foreign_vat"]),
            Method::new("_inverse_foreign_vat", fiscal_position::_inverse_foreign_vat),
            Method::new("map_tax", fiscal_position::map_tax),
            Method::new("map_account", fiscal_position::map_account),
            // @api.onchange('country_id')
            Method::new("_onchange_country_id", fiscal_position::_onchange_country_id).onchange(&["country_id"]),
            // @api.onchange('country_group_id')
            Method::new("_onchange_country_group_id", fiscal_position::_onchange_country_group_id)
                .onchange(&["country_group_id"]),
            // @api.model
            Method::new("_convert_zip_values", fiscal_position::_convert_zip_values).model(),
            // @api.model_create_multi
            Method::new("create", fiscal_position::create).create_multi(),
            Method::new("write", fiscal_position::write),
            // @api.ondelete(at_uninstall=False)
            Method::new("_clear_auto_apply_cache", fiscal_position::_clear_auto_apply_cache).ondelete(false),
            Method::new("_get_first_matching_fpos", fiscal_position::_get_first_matching_fpos),
            Method::new("_get_fpos_validation_functions", fiscal_position::_get_fpos_validation_functions),
            // @api.model
            Method::new("_get_fiscal_position", fiscal_position::_get_fiscal_position).model(),
            Method::new("action_open_related_taxes", fiscal_position::action_open_related_taxes),
            Method::new("action_create_foreign_taxes", fiscal_position::action_create_foreign_taxes),
        ]
    }
}

// ---------------------------------------------------------------------------
// `AccountFiscalPositionAccount` (partner.py:334).
// ---------------------------------------------------------------------------

/// `class AccountFiscalPositionAccount(models.Model)` (partner.py:334): the
/// account-mapping lines of a fiscal position (`_name =
/// 'account.fiscal.position.account'`).
pub struct AccountFiscalPositionAccount;

impl ModelDef for AccountFiscalPositionAccount {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.fiscal.position.account")       // _name
            .description("Accounts Mapping of Fiscal Position") // _description
            .rec_name("position_id")                           // _rec_name
            .check_company_auto(true)                          // _check_company_auto
            .sql_constraint(SqlConstraint::new(
                "_account_src_dest_uniq",
                "unique (position_id,account_src_id,account_dest_id)",
                "An account fiscal position could be defined only one time on same accounts.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("position_id", "account.fiscal.position")
                .string("Fiscal Position")
                .required(true)
                .ondelete("cascade"),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .related("position_id.company_id")
                .store(true),
            FieldDef::many2one("account_src_id", "account.account")
                .string("Account on Product")
                .check_company(true)
                .required(true),
            FieldDef::many2one("account_dest_id", "account.account")
                .string("Account to Use Instead")
                .check_company(true)
                .required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        // the class declares no method
        Vec::new()
    }
}

// ---------------------------------------------------------------------------
// `ResPartner` (partner.py:357) — the `_inherit = 'res.partner'` extension.
// ---------------------------------------------------------------------------

/// `class ResPartner(models.Model)` (partner.py:357): the accounting extension
/// of `res.partner` — a pure extension (`_inherit = 'res.partner'`, no
/// `_name`), registering only the fields and methods this file adds.
pub struct ResPartner;

impl ModelDef for ResPartner {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["res.partner"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("fiscal_country_codes").compute("_compute_fiscal_country_codes"),
            FieldDef::json("fiscal_country_group_codes").compute("_compute_fiscal_country_group_codes"),
            FieldDef::char("partner_vat_placeholder").compute("_compute_partner_vat_placeholder"),
            // implicit relation table (auto-generated)
            FieldDef::many2many("duplicate_bank_partner_ids", "res.partner", "", "", "")
                .compute("_compute_duplicate_bank_partner_ids"),
            // selection=lambda self: self.env['res.partner.bank'].get_available_qr_methods_in_sequence()
            FieldDef::selection("qr_code_method", SelectionSpec::Method("_selection_qr_code_method"))
                .string("Payment QR-code")
                .company_dependent()
                .copy(false),
            FieldDef::char("name").tracking(true),
            FieldDef::monetary("credit", "currency_id")
                .compute("_credit_debit_get")
                .search("_credit_search")
                .string("Total Receivable")
                .help("Total amount this customer owes you.")
                .groups("account.group_account_invoice,account.group_account_readonly"),
            FieldDef::monetary("credit_to_invoice", "currency_id")
                .compute("_compute_credit_to_invoice")
                .groups("account.group_account_invoice,account.group_account_readonly"),
            FieldDef::float("credit_limit")
                .string("Credit Limit")
                .help("Credit limit specific to this partner.")
                .groups("account.group_account_invoice,account.group_account_readonly")
                .company_dependent()
                .copy(false)
                .readonly(false),
            FieldDef::boolean("use_partner_credit_limit")
                .string("Partner Limit")
                .groups("account.group_account_invoice,account.group_account_readonly")
                .compute("_compute_use_partner_credit_limit")
                .inverse("_inverse_use_partner_credit_limit")
                .help("Set a value greater than 0.0 to activate a credit limit check"),
            FieldDef::boolean("show_credit_limit")
                .compute("_compute_show_credit_limit")
                .groups("account.group_account_invoice,account.group_account_readonly"),
            FieldDef::float("days_sales_outstanding")
                .string("Days Sales Outstanding (DSO)")
                .help("[(Total Receivable/Total Revenue) * number of days since the first invoice] for this customer")
                .compute("_compute_days_sales_outstanding"),
            FieldDef::monetary("debit", "currency_id")
                .compute("_credit_debit_get")
                .search("_debit_search")
                .string("Total Payable")
                .help("Total amount you have to pay to this vendor.")
                .groups("account.group_account_invoice,account.group_account_readonly"),
            FieldDef::monetary("total_invoiced", "currency_id")
                .compute("_invoice_total")
                .string("Total Invoiced")
                .groups("account.group_account_invoice,account.group_account_readonly"),
            FieldDef::many2one("currency_id", "res.currency")
                .compute("_get_company_currency")
                .compute_sql("_get_company_currency_sql")
                .compute_sudo(true)
                .readonly(true)
                .string("Currency"), // currency of amount currency
            FieldDef::many2one("property_account_payable_id", "account.account")
                .company_dependent()
                .check_company(true)
                .string("Account Payable")
                .domain(v!(["account_type", "=", "liability_payable"]))
                .ondelete("restrict"),
            FieldDef::boolean("property_account_payable_active")
                .related("property_account_payable_id.active")
                .string("Account Payable Active"),
            FieldDef::many2one("property_account_receivable_id", "account.account")
                .company_dependent()
                .check_company(true)
                .string("Account Receivable")
                .domain(v!(["account_type", "=", "asset_receivable"]))
                .ondelete("restrict"),
            FieldDef::boolean("property_account_receivable_active")
                .related("property_account_receivable_id.active")
                .string("Account Receivable Active"),
            FieldDef::many2one("property_account_position_id", "account.fiscal.position")
                .company_dependent()
                .check_company(true)
                .string("Fiscal Position")
                .help("The fiscal position determines the taxes/accounts used for this contact."),
            FieldDef::many2one("property_payment_term_id", "account.payment.term")
                .company_dependent()
                .check_company(true)
                .string("Customer Payment Terms")
                .ondelete("restrict"),
            FieldDef::many2one("property_supplier_payment_term_id", "account.payment.term")
                .company_dependent()
                .check_company(true)
                .string("Vendor Payment Terms"),
            FieldDef::one2many("ref_company_ids", "res.company", "partner_id")
                .string("Companies that refers to partner"),
            FieldDef::integer("supplier_invoice_count")
                .compute("_compute_supplier_invoice_count")
                .string("# Vendor Bills"),
            FieldDef::integer("account_move_count")
                .compute("_compute_account_move_count")
                .groups("account.group_account_invoice,account.group_account_readonly"),
            FieldDef::one2many("invoice_ids", "account.move", "partner_id")
                .string("Invoices")
                .readonly(true)
                .copy(false),
            FieldDef::one2many("contract_ids", "account.analytic.account", "partner_id")
                .string("Partner Contracts")
                .readonly(true),
            FieldDef::integer("bank_account_count").compute("_compute_bank_count").string("Bank"),
            FieldDef::selection(
                "trust",
                SelectionSpec::Static(vec![
                    ("good".into(), "Good Debtor".into()),
                    ("normal".into(), "Normal Debtor".into()),
                    ("bad".into(), "Bad Debtor".into()),
                ]),
            )
            .string("Degree of trust you have in this debtor")
            .company_dependent(),
            FieldDef::boolean("ignore_abnormal_invoice_date").company_dependent(),
            FieldDef::boolean("ignore_abnormal_invoice_amount").company_dependent(),
            FieldDef::char("global_location_number")
                .string("GLN")
                .help("Global Location Number")
                .compute("_compute_global_location_number")
                .inverse("_inverse_global_location_number"),
            FieldDef::selection(
                "invoice_sending_method",
                SelectionSpec::Static(vec![
                    ("manual".into(), "Manual".into()),
                    ("email".into(), "by Email".into()),
                ]),
            )
            .string("Invoice sending")
            .company_dependent(),
            // selection=[]: to extend
            FieldDef::selection("invoice_edi_format", SelectionSpec::Static(Vec::new()))
                .string("eInvoice format")
                .compute("_compute_invoice_edi_format")
                .inverse("_inverse_invoice_edi_format")
                .compute_sudo(true),
            FieldDef::char("invoice_edi_format_store").company_dependent(),
            // default=lambda self: len(self._fields['invoice_edi_format']._description_selection(self.env))
            FieldDef::boolean("display_invoice_edi_format")
                .default(default_display_invoice_edi_format())
                .store(false),
            FieldDef::many2one("invoice_template_pdf_report_id", "ir.actions.report")
                .string("Invoice report")
                .domain(v!(["id", "in", "available_invoice_template_pdf_report_ids"]))
                .readonly(false)
                .store(true),
            // fields.One2many('ir.actions.report', compute=...) — no inverse field
            o2many_without_inverse("available_invoice_template_pdf_report_ids", "ir.actions.report")
                .compute("_compute_available_invoice_template_pdf_report_ids"),
            FieldDef::boolean("display_invoice_template_pdf_report_id")
                .compute("_compute_display_invoice_template_pdf_report_id"),
            // Computed fields to order the partners as suppliers/customers
            // according to the amount of their generated incoming/outgoing
            // account moves
            FieldDef::integer("supplier_rank").default(v!(0)).copy(false),
            FieldDef::integer("customer_rank").default(v!(0)).copy(false),
            FieldDef::selection(
                "autopost_bills",
                SelectionSpec::Static(vec![
                    ("always".into(), "Always".into()),
                    ("ask".into(), "Ask after 3 validations without edits".into()),
                    ("never".into(), "Never".into()),
                ]),
            )
            .string("Auto-post bills")
            .help("Automatically post bills for this trusted partner")
            .default(v!("ask"))
            .required(true),
            // domain=lambda self: [...] (partner.py:683)
            m2o_with_callable_domain(
                "property_outbound_payment_method_line_id",
                "account.payment.method.line",
                outbound_payment_method_domain(),
            )
            .check_company(true)
            .company_dependent(),
            // domain=lambda self: [...] (partner.py:690)
            m2o_with_callable_domain(
                "property_inbound_payment_method_line_id",
                "account.payment.method.line",
                inbound_payment_method_domain(),
            )
            .check_company(true)
            .company_dependent(),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('company_id', 'country_code') @api.depends_context('allowed_company_ids')
            Method::new("_compute_fiscal_country_codes", computes::_compute_fiscal_country_codes)
                .depends(&["company_id", "country_code"])
                .depends_context(&["allowed_company_ids"]),
            // @api.depends('company_id') @api.depends_context('allowed_company_ids')
            Method::new("_compute_fiscal_country_group_codes", computes::_compute_fiscal_country_group_codes)
                .depends(&["company_id"])
                .depends_context(&["allowed_company_ids"]),
            // The context-dependent `@property _order` (partner.py:392) has no
            // slot in the port's `ModelMeta` (a static string); see the status
            // file.
            // @api.depends_context('company')
            Method::new("_credit_debit_get", computes::_credit_debit_get).depends_context(&["company"]),
            // @api.depends_context('company')
            Method::new("_compute_credit_to_invoice", computes::_compute_credit_to_invoice)
                .depends_context(&["company"]),
            Method::new("_asset_difference_search", computes::_asset_difference_search),
            // @api.model
            Method::new("_credit_search", computes::_credit_search).model(),
            // @api.model
            Method::new("_debit_search", computes::_debit_search).model(),
            Method::new("_invoice_total", computes::_invoice_total),
            // @api.depends('credit')
            Method::new("_compute_days_sales_outstanding", computes::_compute_days_sales_outstanding)
                .depends(&["credit"]),
            Method::new(
                "_compute_available_invoice_template_pdf_report_ids",
                computes::_compute_available_invoice_template_pdf_report_ids,
            ),
            Method::new(
                "_compute_display_invoice_template_pdf_report_id",
                computes::_compute_display_invoice_template_pdf_report_id,
            ),
            Method::new("_get_company_currency", computes::_get_company_currency),
            Method::new("_get_company_currency_sql", computes::_get_company_currency_sql),
            // @api.depends('additional_identifiers')
            Method::new("_compute_global_location_number", computes::_compute_global_location_number)
                .depends(&["additional_identifiers"]),
            Method::new("_inverse_global_location_number", computes::_inverse_global_location_number),
            Method::new("_compute_bank_count", computes::_compute_bank_count),
            // @api.depends_context('allowed_company_ids')
            Method::new("_compute_supplier_invoice_count", computes::_compute_supplier_invoice_count)
                .depends_context(&["allowed_company_ids"]),
            // @api.depends_context('company') @api.depends('country_code', 'commercial_partner_id.invoice_edi_format_store')
            Method::new("_compute_invoice_edi_format", computes::_compute_invoice_edi_format)
                .depends_context(&["company"])
                .depends(&["country_code", "commercial_partner_id.invoice_edi_format_store"]),
            Method::new("_inverse_invoice_edi_format", computes::_inverse_invoice_edi_format),
            // @api.depends_context('company')
            Method::new("_compute_use_partner_credit_limit", computes::_compute_use_partner_credit_limit)
                .depends_context(&["company"]),
            Method::new("_inverse_use_partner_credit_limit", computes::_inverse_use_partner_credit_limit),
            // @api.depends_context('company')
            Method::new("_compute_show_credit_limit", computes::_compute_show_credit_limit)
                .depends_context(&["company"]),
            Method::new(
                "_compute_application_statistics_hook",
                computes::_compute_application_statistics_hook,
            ),
            Method::new("_get_account_statistics_count", computes::_get_account_statistics_count),
            Method::new("_get_suggested_invoice_edi_format", computes::_get_suggested_invoice_edi_format),
            Method::new("_find_accounting_partner", methods::_find_accounting_partner),
            // @api.model
            Method::new("_commercial_fields", methods::_commercial_fields).model(),
            Method::new("action_view_partner_invoices", methods::action_view_partner_invoices),
            Method::new("_has_invoice", methods::_has_invoice),
            Method::new("_can_edit_country", methods::_can_edit_country),
            Method::new("_has_confirmed_documents", methods::_has_confirmed_documents),
            // @api.constrains('additional_identifiers', 'vat')
            Method::new("_check_identifier_combination", methods::_check_identifier_combination)
                .constrains(&["additional_identifiers", "vat"]),
            // @api.model
            Method::new(
                "_get_portal_additional_identifiers_whitelist",
                methods::_get_portal_additional_identifiers_whitelist,
            )
            .model(),
            Method::new("write", methods::partner_write),
            // @api.model_create_multi
            Method::new("create", methods::partner_create).create_multi(),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_if_partner_in_account_move", methods::_unlink_if_partner_in_account_move)
                .ondelete(false),
            Method::new("_increase_rank", methods::_increase_rank),
            Method::new("_get_frontend_writable_fields", methods::_get_frontend_writable_fields),
            Method::new("_get_vat_required_valid", methods::_get_vat_required_valid),
            // @api.model
            Method::new(
                "get_partner_localisation_fields_required_to_invoice",
                methods::get_partner_localisation_fields_required_to_invoice,
            )
            .model(),
            // EDI (partner.py:982)
            // @api.model
            Method::new("_import_retrieve_customer_from_vat", edi::_import_retrieve_customer_from_vat).model(),
            // @api.model
            Method::new(
                "_import_retrieve_customer_from_bank_account_number",
                edi::_import_retrieve_customer_from_bank_account_number,
            )
            .model(),
            // @api.model
            Method::new("_import_retrieve_customer_from_phone", edi::_import_retrieve_customer_from_phone).model(),
            // @api.model
            Method::new("_import_retrieve_customer_from_email", edi::_import_retrieve_customer_from_email).model(),
            // @api.model
            Method::new("_import_retrieve_customer_from_name", edi::_import_retrieve_customer_from_name).model(),
            // @api.model
            Method::new(
                "_import_retrieve_customer_from_additional_identifiers",
                edi::_import_retrieve_customer_from_additional_identifiers,
            )
            .model(),
            // @api.model
            Method::new("_import_retrieve_customer", edi::_import_retrieve_customer).model(),
            Method::new("_retrieve_partner", edi::_retrieve_partner),
            // @api.depends('country_id')
            Method::new("_compute_partner_vat_placeholder", computes::_compute_partner_vat_placeholder)
                .depends(&["country_id"]),
            // @api.depends('bank_ids.duplicate_bank_partner_ids')
            Method::new("_compute_duplicate_bank_partner_ids", computes::_compute_duplicate_bank_partner_ids)
                .depends(&["bank_ids.duplicate_bank_partner_ids"]),
            Method::new("_compute_account_move_count", computes::_compute_account_move_count),
            Method::new("action_open_business_doc", methods::action_open_business_doc),
            // @api.model
            Method::new("_clear_removed_edi_formats", edi::_clear_removed_edi_formats).model(),
            // The `selection=` lambda of `qr_code_method` (partner.py:364) — the
            // port registers the lambda as a method, the shape
            // `SelectionSpec::Method` needs (see the status file).
            Method::new("_selection_qr_code_method", methods::_selection_qr_code_method),
        ]
    }
}

/// The classes of this unit, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(AccountFiscalPosition),
        Arc::new(AccountFiscalPositionAccount),
        Arc::new(ResPartner),
    ]
}

// ---------------------------------------------------------------------------
// Field helpers (the Python lambdas of the field declarations)
// ---------------------------------------------------------------------------

/// `default=lambda self: self.env.company` (partner.py:49): the port's default
/// methods return a `Value` (contract §13), so the company id.
fn default_company_id() -> DefaultFn {
    Arc::new(|recs: &Records| {
        Box::pin(async move {
            let company = recs.env().company().await?;
            id_or_false(&company)
        })
    })
}

/// `default=lambda self: len(self._fields['invoice_edi_format']._description_selection(self.env))`
/// (partner.py:654): the number of the selection options of
/// `invoice_edi_format`.
fn default_display_invoice_edi_format() -> DefaultFn {
    Arc::new(|recs: &Records| {
        Box::pin(async move {
            let field = recs.class().get_field("invoice_edi_format")?;
            let keys = odoo_orm::fields_selection::selection_get_values(field, recs).await?;
            Ok(Value::from(keys.len() as i64))
        })
    })
}

/// `domain=lambda self: [('journal_id.active', '=', True), ('payment_type',
/// '=', 'outbound'), ('company_id', 'parent_of', self.env.company.id)]`
/// (partner.py:683).
fn outbound_payment_method_domain() -> odoo_orm::fields::ClosureFn {
    Arc::new(|recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| {
        Box::pin(async move {
            let company_id = recs.env().company().await?.get("id").await?;
            Ok(Ret::Value(v!([
                v!(["journal_id.active", "=", true]),
                v!(["payment_type", "=", "outbound"]),
                v!(["company_id", "parent_of", company_id]),
            ])))
        })
    })
}

/// `domain=lambda self: [('journal_id.active', '=', True), ('payment_type',
/// '=', 'inbound'), ('company_id', 'parent_of', self.env.company.id)]`
/// (partner.py:690).
fn inbound_payment_method_domain() -> odoo_orm::fields::ClosureFn {
    Arc::new(|recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| {
        Box::pin(async move {
            let company_id = recs.env().company().await?.get("id").await?;
            Ok(Ret::Value(v!([
                v!(["journal_id.active", "=", true]),
                v!(["payment_type", "=", "inbound"]),
                v!(["company_id", "parent_of", company_id]),
            ])))
        })
    })
}

/// `fields.Many2one(name)` with a callable `domain=` (partner.py:679,
/// partner.py:686): the `DomainSpec::Callable` has no `From` impl, so the slot
/// is set directly.
fn m2o_with_callable_domain(name: &str, comodel: &str, domain: odoo_orm::fields::ClosureFn) -> FieldDef {
    let mut field = FieldDef::many2one(name, comodel);
    if let FieldArgs::Many2one { domain: slot, .. } = &mut field.args {
        *slot = odoo_orm::fields::DomainSpec::Callable(domain);
    }
    field
}

/// `fields.One2many(name, comodel_name)` with no inverse field
/// (partner.py:662): the port's builder always sets one, so clear it
/// afterwards.
fn o2many_without_inverse(name: &str, comodel: &str) -> FieldDef {
    let mut field = FieldDef::one2many(name, comodel, "");
    if let FieldArgs::One2many { inverse_name, .. } = &mut field.args {
        *inverse_name = None;
    }
    field
}

/// `fields.Many2one(name)` with no `comodel_name` (partner.py:63): the port's
/// builder always sets one, so clear it afterwards.
fn related_many2one_without_comodel(name: &str) -> FieldDef {
    let mut field = FieldDef::many2one(name, "");
    if let FieldArgs::Many2one { comodel, .. } = &mut field.args {
        *comodel = None;
    }
    field
}

/// `@property def _order(self)` (partner.py:392): the search order of
/// `res.partner` when the context asks for a customer/supplier ranking. The
/// port's `ModelMeta.order` is a static string, so the logic is exposed as
/// this helper for the integrator (see the status file).
#[allow(dead_code)]
pub(crate) fn context_order(res_order: &str, partner_search_mode: Option<&str>) -> String {
    match partner_search_mode {
        Some(mode) if mode == "customer" || mode == "supplier" => {
            let order_by_field = format!("{mode}_rank DESC");
            if res_order.is_empty() {
                order_by_field
            } else {
                format!("{order_by_field}, {res_order}")
            }
        }
        _ => res_order.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fiscal_position_meta_describes_the_python_class() {
        let def = AccountFiscalPosition;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("account.fiscal.position"));
        assert_eq!(meta.description.as_deref(), Some("Fiscal Position"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.check_company_auto, Some(true));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "sequence", "name", "active", "company_id", "account_ids", "account_map", "tax_ids",
                "tax_map", "note", "auto_apply", "vat_required", "company_country_id",
                "fiscal_country_codes", "country_id", "is_domestic", "country_group_id", "state_ids",
                "zip_from", "zip_to", "states_count", "foreign_vat", "foreign_vat_header_mode",
            ]
        );
        // the explicit relation of tax_ids
        let tax_ids = fields.iter().find(|f| f.name == "tax_ids").unwrap();
        assert_eq!(tax_ids.comodel(), Some("account.tax"));
        let FieldArgs::Many2many { relation, column1, column2, .. } = &tax_ids.args else {
            panic!("tax_ids is not a many2many");
        };
        assert_eq!(relation.as_deref(), Some("account_fiscal_position_account_tax_rel"));
        assert_eq!(column1.as_deref(), Some("account_fiscal_position_id"));
        assert_eq!(column2.as_deref(), Some("account_tax_id"));
        // company_id: required, readonly, indexed, default = env.company
        let company_id = fields.iter().find(|f| f.name == "company_id").unwrap();
        assert_eq!(company_id.required, Some(true));
        assert_eq!(company_id.readonly, Some(true));
        assert_eq!(company_id.index, Some(odoo_orm::fields::IndexSpec::BTree));
        // the related field without comodel
        let company_country = fields.iter().find(|f| f.name == "company_country_id").unwrap();
        assert_eq!(company_country.comodel(), None);
        assert_eq!(
            company_country.related.as_deref(),
            Some("company_id.account_fiscal_country_id")
        );
        // is_domestic is stored
        let is_domestic = fields.iter().find(|f| f.name == "is_domestic").unwrap();
        assert_eq!(is_domestic.store, Some(true));
    }

    #[test]
    fn test_fiscal_position_account_class() {
        let def = AccountFiscalPositionAccount;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("account.fiscal.position.account"));
        assert_eq!(meta.description.as_deref(), Some("Accounts Mapping of Fiscal Position"));
        assert_eq!(meta.rec_name.as_deref(), Some("position_id"));
        assert_eq!(meta.check_company_auto, Some(true));
        // the modern `models.Constraint`
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_account_src_dest_uniq");
        assert_eq!(
            meta.sql_constraints[0].definition,
            "unique (position_id,account_src_id,account_dest_id)"
        );
        // no method at all
        assert!(def.methods().is_empty());
    }

    #[test]
    fn test_res_partner_is_a_pure_extension() {
        let def = ResPartner;
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.partner".to_string()]);
        // the fields of the extension, in the order of the Python file
        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "fiscal_country_codes", "fiscal_country_group_codes", "partner_vat_placeholder",
                "duplicate_bank_partner_ids", "qr_code_method", "name", "credit", "credit_to_invoice",
                "credit_limit", "use_partner_credit_limit", "show_credit_limit",
                "days_sales_outstanding", "debit", "total_invoiced", "currency_id",
                "property_account_payable_id", "property_account_payable_active",
                "property_account_receivable_id", "property_account_receivable_active",
                "property_account_position_id", "property_payment_term_id",
                "property_supplier_payment_term_id", "ref_company_ids", "supplier_invoice_count",
                "account_move_count", "invoice_ids", "contract_ids", "bank_account_count", "trust",
                "ignore_abnormal_invoice_date", "ignore_abnormal_invoice_amount",
                "global_location_number", "invoice_sending_method", "invoice_edi_format",
                "invoice_edi_format_store", "display_invoice_edi_format",
                "invoice_template_pdf_report_id", "available_invoice_template_pdf_report_ids",
                "display_invoice_template_pdf_report_id", "supplier_rank", "customer_rank",
                "autopost_bills", "property_outbound_payment_method_line_id",
                "property_inbound_payment_method_line_id",
            ]
        );
    }

    #[test]
    fn test_res_partner_methods_match_the_python_definitions() {
        let methods = ResPartner.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        // 53 Python methods (the `_order` property has no slot in the port,
        // see the status file) + `_selection_qr_code_method` (the `selection=`
        // lambda of `qr_code_method`, registered as a method in the port)
        assert_eq!(names.len(), 54);
        // the head of the list, in file order
        assert_eq!(
            &names[..8],
            &[
                "_compute_fiscal_country_codes",
                "_compute_fiscal_country_group_codes",
                "_credit_debit_get",
                "_compute_credit_to_invoice",
                "_asset_difference_search",
                "_credit_search",
                "_debit_search",
                "_invoice_total",
            ]
        );
        // the EDI block
        assert_eq!(names[40], "_import_retrieve_customer_from_vat");
        assert_eq!(names[47], "_retrieve_partner");
        // the tail
        assert_eq!(names[52], "_clear_removed_edi_formats");
        assert_eq!(names[53], "_selection_qr_code_method");
        // every name is unique (a duplicated registration is a porting bug)
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn test_res_partner_decorations() {
        let methods = ResPartner.methods();
        let flags_of = |name: &str| {
            methods
                .iter()
                .find(|m| m.name == name)
                .map(|m| m.flags.clone())
                .unwrap()
        };
        // @api.model
        for name in [
            "_credit_search",
            "_debit_search",
            "_commercial_fields",
            "_get_portal_additional_identifiers_whitelist",
            "get_partner_localisation_fields_required_to_invoice",
            "_import_retrieve_customer_from_vat",
            "_import_retrieve_customer_from_bank_account_number",
            "_import_retrieve_customer_from_phone",
            "_import_retrieve_customer_from_email",
            "_import_retrieve_customer_from_name",
            "_import_retrieve_customer_from_additional_identifiers",
            "_import_retrieve_customer",
            "_clear_removed_edi_formats",
        ] {
            assert!(flags_of(name).model, "{name} must be @api.model");
        }
        // @api.model_create_multi
        assert!(flags_of("create").create_multi);
        // @api.ondelete(at_uninstall=False)
        assert_eq!(
            flags_of("_unlink_if_partner_in_account_move")
                .ondelete
                .map(|flag| flag.at_uninstall),
            Some(false)
        );
        // @api.constrains('additional_identifiers', 'vat')
        assert_eq!(
            flags_of("_check_identifier_combination").constrains,
            vec!["additional_identifiers", "vat"]
        );
        // @api.depends('company_id', 'country_code') + depends_context
        let fiscal = flags_of("_compute_fiscal_country_codes");
        assert_eq!(fiscal.depends, vec!["company_id", "country_code"]);
        assert_eq!(fiscal.depends_context, vec!["allowed_company_ids"]);
        // @api.depends_context('company')
        assert_eq!(flags_of("_credit_debit_get").depends_context, vec!["company"]);
        // `search=_credit_search` on the credit field
        let fields = ResPartner.fields();
        let credit = fields.iter().find(|f| f.name == "credit").unwrap();
        assert_eq!(credit.search.as_ref().and_then(|spec| spec.as_name()), Some("_credit_search"));
        let debit = fields.iter().find(|f| f.name == "debit").unwrap();
        assert_eq!(debit.search.as_ref().and_then(|spec| spec.as_name()), Some("_debit_search"));
        // `compute_sql='_get_company_currency_sql'` on currency_id
        let currency_id = fields.iter().find(|f| f.name == "currency_id").unwrap();
        assert_eq!(
            currency_id.compute_sql.as_ref().and_then(|spec| match spec {
                odoo_orm::fields::ComputeSqlSpec::Name(name) => Some(*name),
                _ => None,
            }),
            Some("_get_company_currency_sql")
        );
    }

    #[test]
    fn test_fiscal_position_decorations() {
        let methods = AccountFiscalPosition.methods();
        let flags_of = |name: &str| {
            methods
                .iter()
                .find(|m| m.name == name)
                .map(|m| m.flags.clone())
                .unwrap()
        };
        // @api.constrains('zip_from', 'zip_to')
        assert_eq!(flags_of("_check_zip").constrains, vec!["zip_from", "zip_to"]);
        // @api.constrains('country_id', 'country_group_id', 'state_ids', 'foreign_vat')
        assert_eq!(
            flags_of("_validate_foreign_vat_country").constrains,
            vec!["country_id", "country_group_id", "state_ids", "foreign_vat"]
        );
        // @api.onchange('country_id', 'foreign_vat')
        assert_eq!(
            flags_of("_onchange_foreign_vat").onchange,
            vec!["country_id", "foreign_vat"]
        );
        // @api.model
        assert!(flags_of("_convert_zip_values").model);
        assert!(flags_of("_get_fiscal_position").model);
        // @api.model_create_multi
        assert!(flags_of("create").create_multi);
        // @api.ondelete(at_uninstall=False)
        assert_eq!(
            flags_of("_clear_auto_apply_cache")
                .ondelete
                .map(|flag| flag.at_uninstall),
            Some(false)
        );
        // @api.depends('company_id.domestic_fiscal_position_id')
        assert_eq!(
            flags_of("_compute_is_domestic").depends,
            vec!["company_id.domestic_fiscal_position_id"]
        );
    }

    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("account.fiscal.position".to_string()),
                Some("account.fiscal.position.account".to_string()),
                // the pure extension has no `_name`
                None,
            ]
        );
        assert_eq!(defs[2].meta().inherit, vec!["res.partner".to_string()]);
    }

    #[test]
    fn test_sql_operators_table() {
        // SQL_OPERATORS (partner.py:24)
        for (operator, text) in [("<", "<"), ("=", "="), (">", ">"), (">=", ">="), ("<=", "<=")] {
            let sql = sql_operator(operator).unwrap();
            assert_eq!(sql.sql_tuple().0, text);
            assert!(sql.is_truthy());
        }
        assert!(sql_operator("ilike").is_none());
        assert!(sql_operator("!=").is_none());
    }

    #[test]
    fn test_ref_vat_table() {
        // a few entries of `_ref_vat` (base res_partner.py:62)
        assert_eq!(ref_vat("be"), Some("BE0477472701"));
        assert_eq!(ref_vat("fr"), Some("FR23334175221"));
        assert_eq!(ref_vat("gr"), Some("EL123456783"));
        assert_eq!(ref_vat("xi"), Some("XI123456782"));
        assert_eq!(ref_vat("zz"), None);
    }

    #[test]
    fn test_bypass_lock_check_marker() {
        // identity in Python, equality of the marker value in the port
        assert_eq!(BYPASS_LOCK_CHECK(), BYPASS_LOCK_CHECK());
        assert_ne!(BYPASS_LOCK_CHECK(), Value::Bool(true));
        assert_ne!(BYPASS_LOCK_CHECK(), Value::Null);
    }

    #[test]
    fn test_context_order_matches_the_python_property() {
        // `@property _order` (partner.py:392): the mode prefix, else unchanged
        assert_eq!(context_order("display_name asc,id desc", None), "display_name asc,id desc");
        assert_eq!(
            context_order("display_name asc,id desc", Some("customer")),
            "customer_rank DESC, display_name asc,id desc"
        );
        assert_eq!(
            context_order("display_name asc,id desc", Some("supplier")),
            "supplier_rank DESC, display_name asc,id desc"
        );
        assert_eq!(context_order("display_name asc", Some("other")), "display_name asc");
        assert_eq!(context_order("", Some("customer")), "customer_rank DESC");
    }

    // -- the pure-logic methods of the fiscal position, on a fixture class --

    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    /// An `account.fiscal.position` class carrying the fields the tested
    /// methods touch, on a detached environment (no database).
    fn test_env_with_fiscal_position() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("account.fiscal.position", ModelMeta::new("account.fiscal.position"));
        let mut fields: Vec<FieldDef> = vec![
            FieldDef::id(),
            FieldDef::char("zip_from"),
            FieldDef::char("zip_to"),
            FieldDef::json("tax_map"),
            FieldDef::json("account_map"),
            FieldDef::boolean("vat_required"),
            FieldDef::integer("sequence"),
            FieldDef::char("foreign_vat"),
        ];
        for field in &mut fields {
            let name = field.name.clone();
            field.setup_attrs("account.fiscal.position", &name);
            class.fields.insert(name, field.clone());
        }
        // the chain order is irrelevant for these name-based dispatches
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in AccountFiscalPosition.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods))))
            .collect();
        let mut registry = Registry::init("fpos_test_db", Vec::new());
        let class = Arc::new(class);
        registry.set_model("account.fiscal.position", Arc::clone(&class));
        // the comodels `map_tax` / `map_account` browse on
        for (name, meta) in [
            ("account.tax", ModelMeta::new("account.tax")),
            ("account.account", ModelMeta::new("account.account")),
        ] {
            let mut comodel = ModelClass::new(name, meta);
            let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
            for method in odoo_orm::models::base_model_methods() {
                chains.entry(method.name.to_string()).or_default().push(method);
            }
            if name == "account.tax" {
                let mut field = FieldDef::many2many(
                    "fiscal_position_ids",
                    "account.fiscal.position",
                    "account_fiscal_position_account_tax_rel",
                    "account_tax_id",
                    "account_fiscal_position_id",
                );
                field.setup_attrs("account.tax", "fiscal_position_ids");
                comodel.fields.insert("fiscal_position_ids".to_string(), field);
            }
            let id = FieldDef::id();
            comodel.fields.insert("id".to_string(), id);
            comodel.methods = chains
                .into_iter()
                .map(|(name, methods)| (name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods))))
                .collect();
            registry.set_model(name, Arc::new(comodel));
        }
        // a null cursor: every query succeeds and selects no row — the m2m
        // fetches return empty relations, like unsaved records
        let cr = odoo::sql_db::Cursor::null("fpos_test_db");
        (
            Environment::new(cr, odoo::init::SUPERUSER_ID, Object::new(), true, Arc::new(registry)).unwrap(),
            class,
        )
    }

    /// A single `account.fiscal.position` record with the given values.
    async fn fpos_of(vals: Object) -> Records {
        let (env, class) = test_env_with_fiscal_position();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.new_record(vals, None, None).await.unwrap()
    }

    /// An empty `account.fiscal.position` recordset on the fixture class.
    fn empty_fpos() -> Records {
        let (env, class) = test_env_with_fiscal_position();
        Records::new(env, class, Vec::<Id>::new())
    }

    /// `await call` + the `Value` the `Ret` carries.
    async fn call_value_of(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.unwrap() {
            Ret::Value(value) => value,
            Ret::Records(recs) => rec_ids_value(&recs).unwrap(),
            Ret::None => Value::Bool(false),
        }
    }

    #[tokio::test]
    async fn test_convert_zip_values_pads_numeric_zip_codes() {
        let recs = empty_fpos();
        // _convert_zip_values('12', '9'): both numeric → rjust to the max length
        let pair = call_value_of(&recs, "_convert_zip_values", &[v!("12"), v!("9")]).await;
        assert_eq!(pair, Value::Tuple(vec![v!("12"), v!("09")]));
        // already equal lengths: unchanged
        let pair = call_value_of(&recs, "_convert_zip_values", &[v!("1200"), v!("0900")]).await;
        assert_eq!(pair, Value::Tuple(vec![v!("1200"), v!("0900")]));
        // non-numeric values are not padded
        let pair = call_value_of(&recs, "_convert_zip_values", &[v!("1A"), v!("B2")]).await;
        assert_eq!(pair, Value::Tuple(vec![v!("1A"), v!("B2")]));
        // one side empty: returned as is
        let pair = call_value_of(&recs, "_convert_zip_values", &[v!("12"), v!("")]).await;
        assert_eq!(pair, Value::Tuple(vec![v!("12"), v!("")]));
        // the Python defaults: empty strings
        let pair = call_value_of(&recs, "_convert_zip_values", &[]).await;
        assert_eq!(pair, Value::Tuple(vec![v!(""), v!("")]));
    }

    #[tokio::test]
    async fn test_check_zip_rejects_half_ranges_and_reversed_ranges() {
        // bool(from) != bool(to): a validation error; `from > to` compares
        // strings lexicographically (Python), so ("50", "100") is reversed
        for (from, to) in [
            (v!("100"), Value::Bool(false)),
            (Value::Bool(false), v!("100")),
            (v!("50"), v!("100")),
        ] {
            let recs = fpos_of(vals! {"zip_from": from.clone(), "zip_to": to.clone()}).await;
            let zf = recs.get("zip_from").await.unwrap();
            let zt = recs.get("zip_to").await.unwrap();
            assert!(
                recs.call("_check_zip", &[], &Object::new()).await.is_err(),
                "zip_from={zf:?} zip_to={zt:?}"
            );
        }
        // a well-formed range passes
        let recs = fpos_of(vals! {"zip_from": "100", "zip_to": "200"}).await;
        recs.call("_check_zip", &[], &Object::new()).await.unwrap();
        // both empty passes
        let recs = fpos_of(vals! {"zip_from": false, "zip_to": false}).await;
        recs.call("_check_zip", &[], &Object::new()).await.unwrap();
    }

    #[tokio::test]
    async fn test_map_tax_on_empty_fiscal_position_is_identity() {
        // if not self: return taxes
        let recs = empty_fpos();
        let taxes = recs.env().model("account.tax").browse(vec![7, 9]);
        let mapped = call_value_of(&recs, "map_tax", &[rec_ids_value(&taxes).unwrap()]).await;
        assert_eq!(mapped, v!([7, 9]));
    }

    #[tokio::test]
    async fn test_map_tax_maps_self_when_no_fiscal_position() {
        // a tax with no `fiscal_position_ids` maps to itself
        let recs = fpos_of(vals! {"tax_map": v!({})}).await;
        let taxes = recs.env().model("account.tax").browse(vec![7]);
        let mapped = call_value_of(&recs, "map_tax", &[rec_ids_value(&taxes).unwrap()]).await;
        assert_eq!(mapped, v!([7]));
    }

    #[tokio::test]
    async fn test_map_account_uses_the_account_map() {
        // map_account: the mapped id from account_map, else the account itself
        let recs = fpos_of(vals! {"account_map": v!({"5": 9})}).await;
        let account = recs.env().model("account.account").browse(vec![5]);
        let mapped = call_value_of(&recs, "map_account", &[rec_ids_value(&account).unwrap()]).await;
        assert_eq!(mapped, v!([9]));
        // a missing key falls back on the account id
        let account = recs.env().model("account.account").browse(vec![3]);
        let mapped = call_value_of(&recs, "map_account", &[rec_ids_value(&account).unwrap()]).await;
        assert_eq!(mapped, v!([3]));
    }

    #[tokio::test]
    async fn test_get_fpos_validation_functions_lists_the_five_checks() {
        let recs = empty_fpos();
        let functions = call_value_of(&recs, "_get_fpos_validation_functions", &[]).await;
        assert_eq!(
            functions,
            v!(["vat_required", "zip", "state", "country", "country_group"])
        );
    }
}
