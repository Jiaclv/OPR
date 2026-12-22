//! Port of `odoo/addons/account/models/account_move_line_tax_details.py`
//! (231 lines) and `odoo/addons/account/models/account_move_send.py` (925
//! lines) (unit account-mdl-account_move_line_tax_details).
//!
//! Two Python files, two classes:
//! - `AccountMoveLine` (`account_move_line_tax_details.py:7`): a pure
//!   `_inherit = 'account.move.line'` extension holding the SQL builders of
//!   the tax-details query — ported in [`tax_details`];
//! - `AccountMoveSend` (`account_move_send.py:15`): the `account.move.send`
//!   abstract model shared by the two sending wizards — ported across
//!   [`defaults`], [`alerts`], [`mail`], [`helpers`], [`documents`] and
//!   [`generate`], with the shared dynamic-call helpers in [`shared`].
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod account_move_line_tax_details`, which
//! makes implicit submodule resolution look next to the including file instead
//! of next to this one. With the explicit paths both the unit crate and the
//! real crate (`src/models.rs` doing a plain `pub mod account_move_line_tax_details;`)
//! resolve the same files.

#[path = "account_move_line_tax_details/tax_details.rs"]
pub mod tax_details;
#[path = "account_move_line_tax_details/shared.rs"]
pub mod shared;
#[path = "account_move_line_tax_details/defaults.rs"]
pub mod defaults;
#[path = "account_move_line_tax_details/alerts.rs"]
pub mod alerts;
#[path = "account_move_line_tax_details/mail.rs"]
pub mod mail;
#[path = "account_move_line_tax_details/helpers.rs"]
pub mod helpers;
#[path = "account_move_line_tax_details/documents.rs"]
pub mod documents;
#[path = "account_move_line_tax_details/generate.rs"]
pub mod generate;

use std::sync::Arc;

// The unit convention: every file starts with the prelude import. The two
// `ModelDef`s of this file describe only metadata, so nothing of the prelude
// is used yet (the submodules carry the bodies).
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

use self::defaults as send_defaults;
use self::documents as send_documents;
use self::generate as send_generate;
use self::helpers as send_helpers;
use self::mail as send_mail;

// ---------------------------------------------------------------------------
// `AccountMoveLine` (account_move_line_tax_details.py:7).
// ---------------------------------------------------------------------------

/// `class AccountMoveLine(models.Model)` (account_move_line_tax_details.py:7):
/// `_inherit = 'account.move.line'`, the SQL builders of the tax details
/// sub-query. The range declares no field.
pub struct AccountMoveLine;

impl ModelDef for AccountMoveLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'account.move.line'`, no `_name`: a pure extension.
        ModelMeta::extending(&["account.move.line"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new(
                "_get_extra_query_base_tax_line_mapping",
                tax_details::_get_extra_query_base_tax_line_mapping,
            )
            .model(),
            Method::new("_get_query_tax_details_aml_fields", tax_details::_get_query_tax_details_aml_fields).model(),
            Method::new("_get_query_tax_details", tax_details::_get_query_tax_details).model(),
            Method::new("_get_query_tax_details_from_domain", tax_details::_get_query_tax_details_from_domain).model(),
        ]
    }
}

// ---------------------------------------------------------------------------
// `AccountMoveSend` (account_move_send.py:15).
// ---------------------------------------------------------------------------

/// `class AccountMoveSend(models.AbstractModel)` (account_move_send.py:15):
/// shared class between the two sending wizards. See
/// `account.move.send.batch.wizard` for multiple invoices sending wizard
/// (async) and `account.move.send.wizard` for single invoice sending wizard
/// (sync).
pub struct AccountMoveSend;

impl ModelDef for AccountMoveSend {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.move.send")                        // _name
            .description("Shared Send Invoice Wizard Functions")   // _description
            .abstract_()                                           // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // === DEFAULTS (account_move_send.py:23-115, defaults.rs) ===
            Method::new("_get_default_sending_methods", send_defaults::_get_default_sending_methods).model(),
            Method::new("_get_all_extra_edis", send_defaults::_get_all_extra_edis).model(),
            Method::new("_get_default_extra_edis", send_defaults::_get_default_extra_edis).model(),
            Method::new("_get_default_invoice_edi_format", send_defaults::_get_default_invoice_edi_format).model(),
            Method::new("_get_default_pdf_report_id", send_defaults::_get_default_pdf_report_id).model(),
            Method::new("_get_default_mail_template_id", send_defaults::_get_default_mail_template_id).model(),
            Method::new("_get_default_sending_settings", send_defaults::_get_default_sending_settings).model(),
            Method::new("_get_applicable_sending_methods", send_defaults::_get_applicable_sending_methods).model(),
            // === ALERTS (account_move_send.py:117-166, alerts.rs) ===
            Method::new("_get_alerts", alerts::_get_alerts).model(),
            // === MAIL (account_move_send.py:168-233, mail.rs) ===
            Method::new(
                "_get_mail_default_field_value_from_template",
                send_mail::_get_mail_default_field_value_from_template,
            )
            .model(),
            Method::new("_get_default_mail_lang", send_mail::_get_default_mail_lang).model(),
            Method::new("_get_default_mail_body", send_mail::_get_default_mail_body).model(),
            Method::new("_get_default_mail_subject", send_mail::_get_default_mail_subject).model(),
            Method::new("_get_default_mail_partner_ids", send_mail::_get_default_mail_partner_ids).model(),
            // === ATTACHMENTS (account_move_send.py:235-330, mail.rs) ===
            Method::new(
                "_get_default_mail_attachments_widget",
                send_mail::_get_default_mail_attachments_widget,
            )
            .model(),
            Method::new(
                "_get_placeholder_mail_attachments_data",
                send_mail::_get_placeholder_mail_attachments_data,
            )
            .model(),
            Method::new(
                "_get_placeholder_mail_template_dynamic_attachments_data",
                send_mail::_get_placeholder_mail_template_dynamic_attachments_data,
            )
            .model(),
            Method::new("_get_invoice_extra_attachments", send_mail::_get_invoice_extra_attachments).model(),
            Method::new("_get_invoice_extra_attachments_data", send_mail::_get_invoice_extra_attachments_data).model(),
            Method::new("_get_mail_template_attachments_data", send_mail::_get_mail_template_attachments_data).model(),
            // === HELPERS (account_move_send.py:332-407, helpers.rs) ===
            Method::new("_raise_danger_alerts", send_helpers::_raise_danger_alerts).model(),
            Method::new("_check_move_constraints", send_helpers::_check_move_constraints).model(),
            Method::new("_get_move_constraints", send_helpers::_get_move_constraints).model(),
            Method::new("_check_invoice_report", send_helpers::_check_invoice_report).model(),
            Method::new("_format_error_text", send_helpers::_format_error_text).model(),
            Method::new("_format_error_html", send_helpers::_format_error_html).model(),
            Method::new("_display_attachments_widget", send_helpers::_display_attachments_widget).model(),
            Method::new("_is_applicable_to_company", send_helpers::_is_applicable_to_company).model(),
            Method::new("_is_applicable_to_move", send_helpers::_is_applicable_to_move).model(),
            // === SENDING METHODS / DOCUMENT GENERATION
            //     (account_move_send.py:409-815, documents.rs) ===
            Method::new(
                "_hook_invoice_document_before_pdf_report_render",
                send_documents::_hook_invoice_document_before_pdf_report_render,
            )
            .model(),
            Method::new("_prepare_invoice_pdf_report", send_documents::_prepare_invoice_pdf_report).model(),
            Method::new(
                "_prepare_invoice_proforma_pdf_report",
                send_documents::_prepare_invoice_proforma_pdf_report,
            )
            .model(),
            Method::new(
                "_hook_invoice_document_after_pdf_report_render",
                send_documents::_hook_invoice_document_after_pdf_report_render,
            )
            .model(),
            Method::new("_link_invoice_documents", send_documents::_link_invoice_documents).model(),
            Method::new("_hook_if_errors", send_documents::_hook_if_errors).model(),
            Method::new("_hook_if_success", send_documents::_hook_if_success).model(),
            Method::new(
                "_send_notifications_to_partners",
                send_documents::_send_notifications_to_partners,
            )
            .model(),
            Method::new("_send_mail", send_documents::_send_mail).model(),
            Method::new("_get_mail_layout", send_documents::_get_mail_layout).model(),
            Method::new("_get_mail_params", send_documents::_get_mail_params).model(),
            Method::new("_generate_dynamic_reports", send_documents::_generate_dynamic_reports).model(),
            Method::new("_send_mails", send_documents::_send_mails).model(),
            Method::new("_can_commit", send_documents::_can_commit).model(),
            Method::new(
                "_call_web_service_before_invoice_pdf_render",
                send_documents::_call_web_service_before_invoice_pdf_render,
            )
            .model(),
            Method::new(
                "_call_web_service_after_invoice_pdf_render",
                send_documents::_call_web_service_after_invoice_pdf_render,
            )
            .model(),
            Method::new("_generate_invoice_documents", send_documents::_generate_invoice_documents).model(),
            Method::new(
                "_generate_invoice_fallback_documents",
                send_documents::_generate_invoice_fallback_documents,
            )
            .model(),
            // === THE GENERATION ENTRY POINTS (account_move_send.py:817-925,
            //     generate.rs) ===
            // `def _check_sending_data(self, moves, **custom_settings)` — no
            // `@api.model` decorator in the Python source (line 817).
            Method::new("_check_sending_data", send_generate::_check_sending_data),
            Method::new(
                "_generate_and_send_invoices_post_commit",
                send_generate::_generate_and_send_invoices_post_commit,
            )
            .model(),
            // `@api.model` + `@after_commit` (account/tools/after_commit.py):
            // the post-commit scheduling is part of the ported body.
            Method::new(
                "_generate_and_send_pending_invoices",
                send_generate::_generate_and_send_pending_invoices,
            )
            .model(),
            Method::new("_generate_and_send_invoices", send_generate::_generate_and_send_invoices).model(),
        ]
    }
}

/// The classes of this unit file, in the order of the Python files (the
/// `account_move_line_tax_details.py` extension first, then
/// `account_move_send.py`), for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMoveLine), Arc::new(AccountMoveSend)]
}

#[cfg(test)]
#[path = "account_move_line_tax_details/tests.rs"]
mod tests;
