//! Port of `odoo/addons/account/models/account_move.py` lines 7470-8501
//! (unit account-mdl-account_move_7): the portal payment values, the
//! accounting-date / lock-date helpers, the QR-code and sending machinery,
//! the report filenames, the EDI export preparation, the opening-balance
//! statements, the tooling helpers, the mail.thread extensions and the hooks
//! of this range.
//!
//! The Python class here is a pure `_inherit = 'account.move'` continuation of
//! `AccountMove`: no field is declared in the range, only methods. The
//! *defining* part of `AccountMove` (its fields and the methods whose `def`
//! lies before line 1583) is ported by unit account-mdl-account_move_2 in
//! `models/account_move_2.rs`; [`AccountMove7`] below registers only the
//! methods of this range through `ModelMeta::extending(&["account.move"])`.
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`helpers`]: small shared helpers (dynamic-call shapes, `formatLang` /
//!   `format_date` / `format_amount`, generic recordset references);
//! - [`payment_values`]: the next-payment values of the portal —
//!   Python L7470-7576;
//! - [`accounting_dates`]: `_get_accounting_date`, the lock dates and the
//!   preview values — Python L7578-7657;
//! - [`qr_and_send`]: the QR codes, the send wizards, the PDF proforma, the
//!   legal documents and the report filenames — Python L7659-7827;
//! - [`edi`]: the EDI export values, the discount account, the template
//!   reports and the opening-balance statements — Python L7829-7959;
//! - [`tooling`]: the `_field_will_change` family, `_disable_recursion`,
//!   `_conditional_add_to_compute` — Python L7961-8033, L8260-8272;
//! - [`mail_thread`]: the mail.thread extensions — Python L8035-8258;
//! - [`hooks`]: the HOOKS block — Python L8274-8501.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_move_7`, which makes implicit
// submodule resolution look next to the including file instead of next to this
// one. With the explicit paths both the unit crate and the real crate
// (`src/models.rs` doing a plain `pub mod account_move_7;`) resolve the same
// files.
#[path = "account_move_7/helpers.rs"]
pub mod helpers;
#[path = "account_move_7/payment_values.rs"]
pub mod payment_values;
#[path = "account_move_7/accounting_dates.rs"]
pub mod accounting_dates;
#[path = "account_move_7/qr_and_send.rs"]
pub mod qr_and_send;
#[path = "account_move_7/edi.rs"]
pub mod edi;
#[path = "account_move_7/tooling.rs"]
pub mod tooling;
#[path = "account_move_7/mail_thread.rs"]
pub mod mail_thread;
#[path = "account_move_7/hooks.rs"]
pub mod hooks;

#[cfg(test)]
#[path = "account_move_7/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::ModelMeta;

/// `class AccountMove(models.Model)` — the part ported by this unit
/// (`account_move.py` lines 7470-8501). A pure `_inherit` extension: the model
/// definition (fields and the earlier methods) is registered by units
/// account-mdl-account_move_2..6 in `models/account_move_2.rs` ...
/// `models/account_move_6.rs`.
pub struct AccountMove7;

impl ModelDef for AccountMove7 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: `_inherit = 'account.move'` without `_name`
        ModelMeta::extending(&["account.move"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // --- portal payment values (payment_values.rs) ---
            Method::new(
                "_get_invoice_next_payment_values",
                payment_values::_get_invoice_next_payment_values,
            ),
            Method::new(
                "_get_invoice_portal_extra_values",
                payment_values::_get_invoice_portal_extra_values,
            ),
            // --- accounting dates and lock dates (accounting_dates.rs) ---
            Method::new("_get_accounting_date", accounting_dates::_get_accounting_date),
            Method::new(
                "_get_violated_lock_dates",
                accounting_dates::_get_violated_lock_dates,
            ),
            Method::new("_get_lock_date_message", accounting_dates::_get_lock_date_message),
            Method::new(
                "_move_dict_to_preview_vals",
                accounting_dates::_move_dict_to_preview_vals,
            )
            .model(),
            // --- QR codes and sending (qr_and_send.rs) ---
            Method::new("_generate_qr_code", qr_and_send::_generate_qr_code),
            Method::new(
                "_generate_portal_payment_qr",
                qr_and_send::_generate_portal_payment_qr,
            ),
            Method::new("_get_portal_payment_link", qr_and_send::_get_portal_payment_link),
            Method::new("_generate_and_send", qr_and_send::_generate_and_send),
            Method::new("_get_invoice_pdf_proforma", qr_and_send::_get_invoice_pdf_proforma),
            Method::new(
                "_get_invoice_legal_documents",
                qr_and_send::_get_invoice_legal_documents,
            ),
            Method::new(
                "_get_invoice_legal_documents_all",
                qr_and_send::_get_invoice_legal_documents_all,
            ),
            // EXTENDS mail mail.thread.main.attachment
            Method::new(
                "_message_set_main_attachment_id",
                qr_and_send::_message_set_main_attachment_id,
            ),
            Method::new(
                "_get_invoice_report_filename",
                qr_and_send::_get_invoice_report_filename,
            ),
            Method::new(
                "_get_invoice_mail_template_dynamic_report_filename",
                qr_and_send::_get_invoice_mail_template_dynamic_report_filename,
            ),
            Method::new(
                "_get_invoice_proforma_pdf_report_filename",
                qr_and_send::_get_invoice_proforma_pdf_report_filename,
            ),
            // --- EDI export, statements (edi.rs) ---
            Method::new("_prepare_edi_vals_to_export", edi::_prepare_edi_vals_to_export),
            Method::new(
                "_get_discount_allocation_account",
                edi::_get_discount_allocation_account,
            ),
            Method::new(
                "_get_available_invoice_template_pdf_report_ids",
                edi::_get_available_invoice_template_pdf_report_ids,
            ),
            Method::new("is_overdue_invoice", edi::is_overdue_invoice),
            Method::new(
                "_create_opening_balance_bank_statements",
                edi::_create_opening_balance_bank_statements,
            ),
            // --- TOOLING (tooling.rs) ---
            Method::new("_first_date", tooling::_first_date).model(),
            Method::new("_field_will_change", tooling::_field_will_change).model(),
            Method::new(
                "_cleanup_write_orm_values",
                tooling::_cleanup_write_orm_values,
            )
            .model(),
            Method::new("_field_will_change_list", tooling::_field_will_change_list),
            // `@contextmanager`: the `with` body cannot travel through the
            // calling convention (contract §13) — the logic is ported as the
            // free function `tooling::disable_recursion` taking the body
            // closure; the registered body is a `todo!` (see the status file).
            Method::new("_disable_recursion", tooling::_disable_recursion),
            // --- MAIL.THREAD (mail_thread.rs) ---
            Method::new(
                "_mailing_get_default_domain",
                mail_thread::_mailing_get_default_domain,
            ),
            Method::new("_routing_check_route", mail_thread::_routing_check_route).model(),
            Method::new("message_new", mail_thread::message_new).model(),
            // EXTENDS mail mail.thread.main.attachment
            Method::new(
                "_attachment_fields_to_clear",
                mail_thread::_attachment_fields_to_clear,
            ),
            // EXTENDS mail mail.thread
            Method::new("_message_post_after_hook", mail_thread::_message_post_after_hook),
            // EXTENDS mail mail.thread
            Method::new("_creation_subtype", mail_thread::_creation_subtype),
            // EXTENDS mail mail.thread
            Method::new(
                "_track_log_get_default_subtype",
                mail_thread::_track_log_get_default_subtype,
            ),
            // EXTENDS mail mail.thread
            Method::new("_creation_message", mail_thread::_creation_message),
            // EXTENDS mail mail.thread
            Method::new(
                "_notify_by_email_prepare_rendering_context",
                mail_thread::_notify_by_email_prepare_rendering_context,
            ),
            // EXTENDS mail mail.thread
            Method::new(
                "_get_mail_thread_data_attachments",
                mail_thread::_get_mail_thread_data_attachments,
            ),
            // EXTENDS mail mail.thread
            Method::new("_get_lang", mail_thread::_get_lang),
            // --- TOOLING (tooling.rs) ---
            // The `condition` callable cannot travel through a dynamic call
            // (contract §13): the logic is ported as the free function
            // `tooling::conditional_add_to_compute` taking the closure; the
            // registered body is a `todo!` (see the status file).
            Method::new("_conditional_add_to_compute", tooling::_conditional_add_to_compute),
            // --- HOOKS (hooks.rs) ---
            Method::new(
                "_action_invoice_ready_to_be_sent",
                hooks::_action_invoice_ready_to_be_sent,
            ),
            Method::new("_is_ready_to_be_sent", hooks::_is_ready_to_be_sent),
            Method::new("_can_force_cancel", hooks::_can_force_cancel),
            // `@contextmanager`: see `_disable_recursion` above; the logic is
            // ported as the free function `hooks::send_only_when_ready`.
            Method::new("_send_only_when_ready", hooks::_send_only_when_ready),
            Method::new("_invoice_paid_hook", hooks::_invoice_paid_hook),
            Method::new(
                "_get_lines_onchange_currency",
                hooks::_get_lines_onchange_currency,
            ),
            Method::new(
                "_get_invoice_in_payment_state",
                hooks::_get_invoice_in_payment_state,
            )
            .model(),
            Method::new("_get_name_invoice_report", hooks::_get_name_invoice_report),
            Method::new("_is_downpayment", hooks::_is_downpayment),
            Method::new("_refunds_origin_required", hooks::_refunds_origin_required),
            Method::new("_set_reversed_entry", hooks::_set_reversed_entry),
            Method::new(
                "get_invoice_localisation_fields_required_to_invoice",
                hooks::get_invoice_localisation_fields_required_to_invoice,
            )
            .model(),
            Method::new("get_extra_print_items", hooks::get_extra_print_items),
            Method::new("_get_move_zip_export_docs", hooks::_get_move_zip_export_docs),
            Method::new("_get_move_lines_to_report", hooks::_get_move_lines_to_report),
            // `@staticmethod`
            Method::new("_can_commit", hooks::_can_commit),
            Method::new("get_import_templates", hooks::get_import_templates).model(),
            Method::new(
                "_get_document_attachments_to_sync",
                hooks::_get_document_attachments_to_sync,
            ),
            Method::new("get_cash_roundings", hooks::get_cash_roundings),
            Method::new(
                "_get_document_partner_ident_line",
                hooks::_get_document_partner_ident_line,
            ),
        ]
    }
}

/// The model classes of this unit, in the order of the Python file: the range
/// only extends `account.move`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMove7)]
}
