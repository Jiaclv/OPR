//! Port of `odoo/addons/account/models/res_partner_bank.py` (unit
//! account-mdl-res_currency): the `ResPartnerBank` redefinition of
//! `res.partner.bank` (`_name` kept, `_inherit = ['res.partner.bank',
//! 'mail.thread', 'mail.activity.mixin']`) — the journal relation, the
//! phishing warnings, the trusted-account bookkeeping and the QR-code hooks.
//!
//! The method bodies live in the submodules next to this file:
//! [`partner_bank_methods`] (the computes, the checks and the CRUD) and
//! [`partner_bank_qr`] (the QR-code building, with the small
//! `werkzeug.urls.url_encode` port the report URL needs).

#[path = "partner_bank_methods.rs"]
pub mod partner_bank_methods;
#[path = "partner_bank_qr.rs"]
pub mod partner_bank_qr;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
/// `class ResPartnerBank(models.Model)` (res_partner_bank.py:10): the bank
/// accounts, extended for accounting (the journal, the phishing warnings and
/// the trust workflow).
pub struct ResPartnerBank;

impl ModelDef for ResPartnerBank {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'res.partner.bank'` kept with
        // `_inherit = ['res.partner.bank', 'mail.thread', 'mail.activity.mixin']`
        // (the redefinition case of contract §4)
        ModelMeta {
            inherit: vec![
                "res.partner.bank".into(),
                "mail.thread".into(),
                "mail.activity.mixin".into(),
            ],
            ..ModelMeta::new("res.partner.bank")
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::one2many("journal_id", "account.journal", "bank_account_id")
                .string("Account Journal")
                .domain(DomainSpec::from("[('type', '=', 'bank')]"))
                .readonly(true)
                .check_company(true)
                .help("The accounting journal corresponding to this bank account."),
            FieldDef::boolean("has_phishing_warnings").compute("_compute_has_phishing_warnings").store(true),
            FieldDef::json("phishing_warnings").compute("_compute_phishing_warnings").help(
                "Technical field used to display warnings if there's a potential phishing risk",
            ),
            FieldDef::integer("partner_supplier_rank").related("partner_id.supplier_rank"),
            FieldDef::integer("partner_customer_rank").related("partner_id.customer_rank"),
            FieldDef::one2many("related_moves", "account.move", "partner_bank_id"),
            // `selection_add=[('iban', 'IBAN'), ('clabe', 'CLABE')]` (res_partner_bank.py:26):
            // the extension of the base field's selection — the base
            // `selection` parameter is not given again (`None` keeps the
            // inherited one, which the registry merges with `selection_add`)
            {
                let mut field = FieldDef::selection("account_type", SelectionSpec::Static(Vec::new()));
                field.args = odoo_orm::fields::FieldArgs::Selection {
                    selection: None,
                    selection_add: Some(vec![
                        ("iban".to_string(), Some("IBAN".to_string())),
                        ("clabe".to_string(), Some("CLABE".to_string())),
                    ]),
                    order_by_key: None,
                    validate: None,
                    ondelete: None,
                };
                field
            },
            // Add tracking to the base fields
            FieldDef::char("bank_bic").tracking(true),
            FieldDef::boolean("active").tracking(true),
            FieldDef::char("account_number").tracking(true),
            FieldDef::char("holder_name").tracking(true),
            FieldDef::char("clearing_number").tracking(true),
            FieldDef::many2one("partner_id", "res.partner").tracking(true),
            FieldDef::boolean("user_has_group_validate_bank_account")
                .compute("_compute_user_has_group_validate_bank_account"),
            FieldDef::boolean("allow_out_payment").tracking(true).help(
                "Sending fake invoices with a fraudulent account number is a common phishing practice. \
                 To protect yourself, always verify new bank account numbers, preferably by calling the vendor, as phishing \
                 usually happens when their emails are compromised. Once verified, you can activate the ability to send money.",
            ),
            FieldDef::boolean("lock_trust_fields").compute("_compute_lock_trust_fields"),
            FieldDef::many2many("duplicate_bank_partner_ids", "res.partner", "", "", "")
                .compute("_compute_duplicate_bank_partner_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        use partner_bank_methods as m;
        use partner_bank_qr as qr;
        vec![
            // @api.depends('country_id')
            Method::new("_compute_account_type", m::_compute_account_type).depends(&["country_id"]),
            // @api.model
            Method::new("retrieve_account_type", m::retrieve_account_type).model(),
            // @api.constrains('journal_id')
            Method::new("_check_journal_id", m::_check_journal_id).constrains(&["journal_id"]),
            Method::new("_check_allow_out_payment", m::_check_allow_out_payment),
            // @api.depends('account_number')
            Method::new("_compute_duplicate_bank_partner_ids", m::_compute_duplicate_bank_partner_ids)
                .depends(&["account_number"]),
            Method::new(
                "_compute_phishing_warnings",
                m::_compute_phishing_warnings,
            )
            .depends(&["allow_out_payment", "account_type", "sanitized_account_number", "partner_id.country_id", "country_id"]),
            // @api.depends('phishing_warnings')
            Method::new("_compute_has_phishing_warnings", m::_compute_has_phishing_warnings)
                .depends(&["phishing_warnings"]),
            Method::new("_get_money_transfer_services", m::_get_money_transfer_services),
            // @api.depends('account_number') @api.depends_context('uid')
            Method::new("_compute_user_has_group_validate_bank_account", m::_compute_user_has_group_validate_bank_account)
                .depends(&["account_number"])
                .depends_context(&["uid"]),
            // @api.depends('allow_out_payment')
            Method::new("_compute_lock_trust_fields", m::_compute_lock_trust_fields).depends(&["allow_out_payment"]),
            Method::new("_build_qr_code_vals", qr::_build_qr_code_vals),
            Method::new("build_qr_code_url", qr::build_qr_code_url),
            Method::new("build_qr_code_base64", qr::build_qr_code_base64),
            Method::new("build_qr_code_value", qr::build_qr_code_value),
            Method::new("_get_qr_vals", qr::_get_qr_vals),
            Method::new("_get_qr_code_generation_params", qr::_get_qr_code_generation_params),
            Method::new("_get_qr_code_url", qr::_get_qr_code_url),
            Method::new("_get_qr_code_base64", qr::_get_qr_code_base64),
            // @api.model
            Method::new("_get_available_qr_methods", qr::_get_available_qr_methods).model(),
            // @api.model
            Method::new("get_available_qr_methods_in_sequence", qr::get_available_qr_methods_in_sequence).model(),
            Method::new("_get_error_messages_for_qr", qr::_get_error_messages_for_qr),
            Method::new("_check_for_qr_code_errors", qr::_check_for_qr_code_errors),
            Method::new("_user_can_trust", m::_user_can_trust),
            Method::new("action_open_business_doc", m::action_open_business_doc),
            // @api.model_create_multi
            Method::new("create", m::create).create_multi(),
            Method::new("write", m::write),
            // @api.model
            Method::new("default_get", m::default_get).model(),
        ]
    }
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The model classes of this unit file, in the order of the Python files, for
/// `models::all()` (the entry module lists the nine classes).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResPartnerBank)]
}
