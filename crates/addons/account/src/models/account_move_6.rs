//! Port of `odoo/addons/account/models/account_move.py` lines 6056-7468
//! (unit account-mdl-account_move_6).
//!
//! The range is the tail of the `AccountMove` class: a pure extension of
//! `account.move` carrying no new field — only the methods whose `def` lies
//! in those lines (the COGS / stock helpers, `_post` and the sequence-gap
//! bookkeeping, the purchase-bill autopost hooks, the public actions, the
//! draft / cancel buttons, the cron entry points and the type helpers). The
//! defining part of `account.move` is ported by unit
//! account-mdl-account_move_2 (`account_move_2.rs`); the other methods of the
//! class belong to the units account-mdl-account_move_3..7.
//!
//! Submodules, by theme (the Python order is kept inside each of them):
//! - [`util`]: the shared dynamic-call and formatting helpers;
//! - [`cogs`]: COGS / price differences / stock quantities, L6056-6230;
//! - [`post`]: `_post` and the sequence-gap bookkeeping, L6232-6617;
//! - [`bills`]: the purchase-order / autopost-bills hooks, L6619-6682;
//! - [`actions`]: the public actions, L6684-7001;
//! - [`reconcile`]: the outstanding-line widgets, L7003-7034;
//! - [`draft`]: the reset-to-draft / cancel buttons, L7036-7223;
//! - [`mail`]: the reload / mail-template helpers, L7225-7295;
//! - [`cron`]: the cron entry points, L7297-7357;
//! - [`helpers`]: the type predicates and report helpers, L7359-7468.

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod account_move_6`, which makes implicit
// submodule resolution look next to the including file instead of next to this
// one. With the explicit paths both the unit crate and the real crate
// (`src/models.rs` doing a plain `pub mod account_move_6;`) resolve the same
// files.
#[path = "account_move_6/util.rs"]
pub mod util;
#[path = "account_move_6/cogs.rs"]
pub mod cogs;
#[path = "account_move_6/post.rs"]
pub mod post;
#[path = "account_move_6/bills.rs"]
pub mod bills;
#[path = "account_move_6/actions.rs"]
pub mod actions;
#[path = "account_move_6/reconcile.rs"]
pub mod reconcile;
#[path = "account_move_6/draft.rs"]
pub mod draft;
#[path = "account_move_6/mail.rs"]
pub mod mail;
#[path = "account_move_6/cron.rs"]
pub mod cron;
#[path = "account_move_6/helpers.rs"]
pub mod helpers;

use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// The methods of `AccountMove` whose `def` lies in lines 6056-7468 of
/// `account_move.py`, registered as a pure `_inherit = 'account.move'`
/// extension.
pub struct AccountMovePart6;

impl ModelDef for AccountMovePart6 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["account.move"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the range declares no field of its own
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // COGS / stock (account_move.py:6056-6230)
            Method::new("_create_cogs_lines", cogs::_create_cogs_lines),
            Method::new("_get_cogs_common_vals", cogs::_get_cogs_common_vals),
            Method::new("_get_cogs_lines_vals", cogs::_get_cogs_lines_vals),
            Method::new("_get_price_difference_lines_vals", cogs::_get_price_difference_lines_vals),
            Method::new("_update_qty_available", cogs::_update_qty_available),
            Method::new("_update_standard_price", cogs::_update_standard_price),
            // `_post` and the sequence bookkeeping (account_move.py:6232-6617)
            Method::new("_post", post::_post),
            Method::new("_set_next_made_sequence_gap", post::_set_next_made_sequence_gap),
            Method::new("_get_sequence_suffix", post::_get_sequence_suffix),
            Method::new("_update_sequence_made_gap", post::_update_sequence_made_gap),
            // purchase orders / autopost bills (account_move.py:6619-6682)
            Method::new("_find_and_set_purchase_orders", bills::_find_and_set_purchase_orders),
            Method::new("_link_bill_origin_to_purchase_orders", bills::_link_bill_origin_to_purchase_orders),
            Method::new("_autopost_bill", bills::_autopost_bill),
            Method::new("_show_autopost_bills_wizard", bills::_show_autopost_bills_wizard),
            // PUBLIC ACTIONS (account_move.py:6684-7001)
            Method::new("open_payments", actions::open_payments),
            Method::new("open_reconcile_view", actions::open_reconcile_view),
            Method::new("action_open_exchange_items", actions::action_open_exchange_items).model(),
            Method::new("action_open_business_doc", actions::action_open_business_doc),
            Method::new("action_update_fpos_values", actions::action_update_fpos_values),
            Method::new("open_created_caba_entries", actions::open_created_caba_entries),
            Method::new("open_adjusting_entries", actions::open_adjusting_entries),
            Method::new("open_adjusting_entry_origin_moves", actions::open_adjusting_entry_origin_moves),
            Method::new("open_journal_items", actions::open_journal_items),
            Method::new("action_open_reversal_moves", actions::action_open_reversal_moves),
            Method::new("action_open_reversed_entry", actions::action_open_reversed_entry),
            Method::new("action_switch_move_type", actions::action_switch_move_type),
            Method::new("get_currency_rate", actions::get_currency_rate),
            Method::new("refresh_invoice_currency_rate", actions::refresh_invoice_currency_rate),
            Method::new("action_register_payment", actions::action_register_payment),
            Method::new("action_force_register_payment", actions::action_force_register_payment),
            Method::new("action_duplicate", actions::action_duplicate),
            Method::new("action_send_and_print", actions::action_send_and_print),
            Method::new("action_invoice_sent", actions::action_invoice_sent),
            Method::new("action_invoice_download_pdf", actions::action_invoice_download_pdf),
            Method::new("action_move_download_all", actions::action_move_download_all),
            Method::new("action_print_pdf", actions::action_print_pdf),
            Method::new("preview_invoice", actions::preview_invoice),
            Method::new("action_reverse", actions::action_reverse),
            Method::new("action_post", actions::action_post),
            Method::new("_get_moves_requiring_confirmation", actions::_get_moves_requiring_confirmation),
            Method::new(
                "action_validate_moves_with_confirmation",
                actions::action_validate_moves_with_confirmation,
            ),
            // outstanding-line widgets (account_move.py:7003-7034)
            Method::new("js_assign_outstanding_line", reconcile::js_assign_outstanding_line),
            Method::new("js_remove_outstanding_partial", reconcile::js_remove_outstanding_partial),
            Method::new("_remove_reconciliation_between_moves", reconcile::_remove_reconciliation_between_moves),
            Method::new("set_moves_checked", reconcile::set_moves_checked),
            // draft / cancel buttons (account_move.py:7036-7223)
            Method::new("_is_draft_disabled", draft::_is_draft_disabled),
            Method::new("button_draft", draft::button_draft),
            Method::new("action_reset_selected_to_draft", draft::action_reset_selected_to_draft),
            Method::new("_get_fields_to_detach", draft::_get_fields_to_detach),
            Method::new("_should_detach_attachments", draft::_should_detach_attachments),
            Method::new("_detach_attachments", draft::_detach_attachments),
            Method::new("_unlink_next_draft_auto_post_moves", draft::_unlink_next_draft_auto_post_moves),
            Method::new("_check_draftable", draft::_check_draftable),
            Method::new("button_hash", draft::button_hash),
            Method::new("button_request_cancel", draft::button_request_cancel),
            Method::new("button_cancel", draft::button_cancel),
            Method::new("action_toggle_block_payment", draft::action_toggle_block_payment),
            Method::new("action_activate_currency", draft::action_activate_currency),
            Method::new("action_delete_duplicates", draft::action_delete_duplicates),
            // reload / mail helpers (account_move.py:7225-7295)
            Method::new("_reset_fields_for_reload", mail::_reset_fields_for_reload),
            Method::new("action_reload_imported_data", mail::action_reload_imported_data),
            Method::new("_get_mail_template", mail::_get_mail_template),
            Method::new("_notify_get_recipients_groups", mail::_notify_get_recipients_groups),
            Method::new("_get_report_base_filename", mail::_get_report_base_filename),
            // CRON (account_move.py:7297-7357)
            Method::new("_autopost_draft_entries", cron::_autopost_draft_entries),
            Method::new("_cron_account_move_send", cron::_cron_account_move_send).model(),
            // HELPER METHODS (account_move.py:7359-7468)
            Method::new("_get_available_action_reports", helpers::_get_available_action_reports),
            Method::new("_is_action_report_available", helpers::_is_action_report_available),
            Method::new("_get_suitable_journal_ids", helpers::_get_suitable_journal_ids).model(),
            Method::new("_get_invoice_filter_type_domain", helpers::_get_invoice_filter_type_domain).model(),
            Method::new("get_invoice_types", helpers::get_invoice_types).model(),
            Method::new("is_invoice", helpers::is_invoice),
            Method::new("is_entry", helpers::is_entry),
            Method::new("is_receipt", helpers::is_receipt),
            Method::new("get_sale_types", helpers::get_sale_types).model(),
            Method::new("is_sale_document", helpers::is_sale_document),
            Method::new("get_purchase_types", helpers::get_purchase_types).model(),
            Method::new("is_purchase_document", helpers::is_purchase_document),
            Method::new("get_inbound_types", helpers::get_inbound_types).model(),
            Method::new("is_inbound", helpers::is_inbound),
            Method::new("get_outbound_types", helpers::get_outbound_types).model(),
            Method::new("is_outbound", helpers::is_outbound),
            Method::new("is_refund", helpers::is_refund),
            Method::new(
                "_get_action_with_base_document_layout_configurator",
                helpers::_get_action_with_base_document_layout_configurator,
            ),
            Method::new("_get_installments_data", helpers::_get_installments_data),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file: the
/// range only extends `account.move` (the class itself is defined by unit
/// account-mdl-account_move_2).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountMovePart6)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = AccountMovePart6;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["account.move".to_string()]);
    }

    #[test]
    fn test_no_fields_in_the_range() {
        // lines 6056-7468 declare only methods
        assert!(AccountMovePart6.fields().is_empty());
    }

    #[test]
    fn test_methods_are_all_registered_in_python_order() {
        let names: Vec<&str> = AccountMovePart6.methods().iter().map(|m| m.name).collect();
        assert_eq!(names.len(), 85);
        // the head of the range, in file order
        assert_eq!(
            &names[..10],
            &[
                "_create_cogs_lines",
                "_get_cogs_common_vals",
                "_get_cogs_lines_vals",
                "_get_price_difference_lines_vals",
                "_update_qty_available",
                "_update_standard_price",
                "_post",
                "_set_next_made_sequence_gap",
                "_get_sequence_suffix",
                "_update_sequence_made_gap",
            ]
        );
        // the public actions block
        assert_eq!(names[14], "open_payments");
        assert_eq!(names[38], "action_post");
        // the draft / cancel block
        assert_eq!(names[45], "_is_draft_disabled");
        assert_eq!(names[46], "button_draft");
        // the type helpers block
        assert_eq!(names[71], "is_invoice");
        assert_eq!(names[74], "get_sale_types");
        assert_eq!(names[84], "_get_installments_data");
        // every name is unique (a duplicated registration is a porting bug)
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn test_api_model_decorations() {
        // the @api.model methods of the range
        let expected: &[&str] = &[
            "action_open_exchange_items",
            "_cron_account_move_send",
            "_get_suitable_journal_ids",
            "_get_invoice_filter_type_domain",
            "get_invoice_types",
            "get_sale_types",
            "get_purchase_types",
            "get_inbound_types",
            "get_outbound_types",
        ];
        let methods = AccountMovePart6.methods();
        for name in expected {
            let method = methods.iter().find(|m| m.name == *name).unwrap();
            assert!(method.flags.model, "{name} must be @api.model");
        }
        // a non-model method of the range
        let is_invoice = methods.iter().find(|m| m.name == "is_invoice").unwrap();
        assert!(!is_invoice.flags.model);
    }

    #[test]
    fn test_defs_lists_the_extension() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().inherit, vec!["account.move".to_string()]);
    }

    #[test]
    fn test_sale_types_tables_match_the_python_lists() {
        use helpers::{inbound_types_value, outbound_types_value, purchase_types_value, sale_types_value};
        // get_sale_types(include_receipts=False)
        assert_eq!(
            sale_types_value(false).unwrap(),
            vec![v!("out_invoice"), v!("out_refund")],
        );
        // get_sale_types(include_receipts=True)
        assert_eq!(
            sale_types_value(true).unwrap(),
            vec![v!("out_invoice"), v!("out_refund"), v!("out_receipt")],
        );
        // get_purchase_types(include_receipts=False/True)
        assert_eq!(
            purchase_types_value(false).unwrap(),
            vec![v!("in_invoice"), v!("in_refund")],
        );
        assert_eq!(
            purchase_types_value(true).unwrap(),
            vec![v!("in_invoice"), v!("in_refund"), v!("in_receipt")],
        );
        // get_invoice_types(include_receipts=True): sale + purchase
        let mut invoice_types = sale_types_value(true).unwrap();
        invoice_types.extend(purchase_types_value(true).unwrap());
        assert_eq!(invoice_types.len(), 6);
        // get_inbound_types(include_receipts=True)
        assert_eq!(
            inbound_types_value(true).unwrap(),
            vec![v!("out_invoice"), v!("in_refund"), v!("out_receipt")],
        );
        // get_outbound_types(include_receipts=True)
        assert_eq!(
            outbound_types_value(true).unwrap(),
            vec![v!("in_invoice"), v!("out_refund"), v!("in_receipt")],
        );
    }

    // -- the type predicates on a fixture `account.move` class --------------

    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    /// A fixture `account.move` class carrying only the `move_type` field and
    /// the methods of this unit, on a detached environment (no database).
    fn test_env_with_move_type() -> (odoo_orm::environments::Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("account.move", ModelMeta::new("account.move"));
        let mut field = FieldDef::selection(
            "move_type",
            odoo_orm::fields::SelectionSpec::Static(
                [
                    ("entry", "Journal Entry"),
                    ("out_invoice", "Customer Invoice"),
                    ("out_refund", "Customer Credit Note"),
                    ("out_receipt", "Sales Receipt"),
                    ("in_invoice", "Vendor Bill"),
                    ("in_refund", "Vendor Credit Note"),
                    ("in_receipt", "Purchase Receipt"),
                ]
                .iter()
                .map(|(v, l)| (v.to_string(), l.to_string()))
                .collect(),
            ),
        );
        field.setup_attrs("account.move", "move_type");
        class.fields.insert("move_type".to_string(), field);
        // the chain order is irrelevant for these name-based dispatches
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in AccountMovePart6.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods))))
            .collect();
        let mut registry = Registry::init("test_db", Vec::new());
        let class = Arc::new(class);
        registry.set_model("account.move", Arc::clone(&class));
        (odoo_orm::environments::Environment::detached(Arc::new(registry)), class)
    }

    /// A singleton `account.move` whose `move_type` is in the cache.
    async fn move_of_type(move_type: &str) -> Records {
        let (env, class) = test_env_with_move_type();
        let recs = Records::new(env, Arc::clone(&class), vec![odoo_orm::identifiers::Id::Db(1)]);
        recs.new_record(vals! {"move_type": move_type}, None, None).await.unwrap()
    }

    #[tokio::test]
    async fn test_is_sale_document_and_friends() {
        // is_sale_document() / is_purchase_document() on every move type
        let cases: &[(&str, bool, bool)] = &[
            ("out_invoice", true, false),
            ("out_refund", true, false),
            ("out_receipt", false, false),
            ("in_invoice", false, true),
            ("in_refund", false, true),
            ("in_receipt", false, false),
            ("entry", false, false),
        ];
        for (move_type, sale, purchase) in cases {
            let recs = move_of_type(move_type).await;
            let is_sale = super::util::call_bool(&recs, "is_sale_document", &[], &Object::new()).await.unwrap();
            let is_purchase =
                super::util::call_bool(&recs, "is_purchase_document", &[], &Object::new()).await.unwrap();
            assert_eq!(is_sale, *sale, "{move_type}");
            assert_eq!(is_purchase, *purchase, "{move_type}");
            // is_invoice() is the disjunction
            let is_invoice = super::util::call_bool(&recs, "is_invoice", &[], &Object::new()).await.unwrap();
            assert_eq!(is_invoice, *sale || *purchase, "{move_type}");
        }
    }

    #[tokio::test]
    async fn test_is_sale_document_with_receipts_and_move_type_arg() {
        // is_sale_document(include_receipts=True) accepts the receipts
        let recs = move_of_type("out_receipt").await;
        assert!(!super::util::call_bool(&recs, "is_sale_document", &[], &Object::new()).await.unwrap());
        assert!(super::util::call_bool(&recs, "is_sale_document", &[v!(true)], &Object::new()).await.unwrap());
        // the explicit move_type argument overrides the field
        assert!(super::util::call_bool(&recs, "is_sale_document", &[v!(true), v!("out_refund")], &Object::new()).await.unwrap());
        assert!(!super::util::call_bool(&recs, "is_sale_document", &[v!(true), v!("in_invoice")], &Object::new()).await.unwrap());
    }

    #[tokio::test]
    async fn test_is_entry_receipt_refund_inbound_outbound() {
        // entry
        let recs = move_of_type("entry").await;
        assert!(super::util::call_bool(&recs, "is_entry", &[], &Object::new()).await.unwrap());
        assert!(!super::util::call_bool(&recs, "is_receipt", &[], &Object::new()).await.unwrap());
        assert!(!super::util::call_bool(&recs, "is_refund", &[], &Object::new()).await.unwrap());
        // receipt
        let recs = move_of_type("in_receipt").await;
        assert!(super::util::call_bool(&recs, "is_receipt", &[], &Object::new()).await.unwrap());
        // refund
        let recs = move_of_type("out_refund").await;
        assert!(super::util::call_bool(&recs, "is_refund", &[], &Object::new()).await.unwrap());
        // inbound/outbound with receipts (the Python defaults)
        // is_inbound: ['out_invoice', 'in_refund', 'out_receipt']
        let recs = move_of_type("out_receipt").await;
        assert!(super::util::call_bool(&recs, "is_inbound", &[], &Object::new()).await.unwrap());
        let recs = move_of_type("in_refund").await;
        assert!(super::util::call_bool(&recs, "is_inbound", &[], &Object::new()).await.unwrap());
        let recs = move_of_type("in_invoice").await;
        assert!(!super::util::call_bool(&recs, "is_inbound", &[], &Object::new()).await.unwrap());
        // is_outbound: ['in_invoice', 'out_refund', 'in_receipt']
        let recs = move_of_type("in_receipt").await;
        assert!(super::util::call_bool(&recs, "is_outbound", &[], &Object::new()).await.unwrap());
        let recs = move_of_type("out_invoice").await;
        assert!(!super::util::call_bool(&recs, "is_outbound", &[], &Object::new()).await.unwrap());
    }

    #[tokio::test]
    async fn test_get_sale_types_through_the_registered_method() {
        let recs = move_of_type("out_invoice").await;
        let types = super::util::call_value(&recs, "get_sale_types", &[], &Object::new()).await.unwrap();
        assert_eq!(types, v!(["out_invoice", "out_refund"]));
        let types = super::util::call_value(&recs, "get_sale_types", &[v!(true)], &Object::new()).await.unwrap();
        assert_eq!(types, v!(["out_invoice", "out_refund", "out_receipt"]));
        // get_invoice_types(include_receipts=True)
        let types = super::util::call_value(&recs, "get_invoice_types", &[v!(true)], &Object::new()).await.unwrap();
        assert_eq!(
            types,
            v!(["out_invoice", "out_refund", "out_receipt", "in_invoice", "in_refund", "in_receipt"]),
        );
    }

    #[tokio::test]
    async fn test_get_invoice_filter_type_domain() {
        // 'sale' / 'purchase' / False per move type (include_receipts=True)
        let cases: &[(&str, &str)] = &[
            ("out_invoice", "sale"),
            ("out_receipt", "sale"),
            ("in_invoice", "purchase"),
            ("in_receipt", "purchase"),
            ("entry", "False"),
        ];
        for (move_type, expected) in cases {
            let recs = move_of_type(move_type).await;
            let domain = super::util::call_value(&recs, "_get_invoice_filter_type_domain", &[v!(*move_type)], &Object::new())
                .await
                .unwrap();
            assert_eq!(domain.to_string(), *expected, "{move_type}");
        }
    }

    #[tokio::test]
    async fn test_get_sequence_suffix_on_a_placeholder_name() {
        // name = '/' (no real sequence yet) → ''
        let (env, class) = test_env_with_move_type();
        let mut field = FieldDef::char("name");
        field.setup_attrs("account.move", "name");
        let class = {
            let mut class = (*class).clone();
            class.fields.insert("name".to_string(), field);
            Arc::new(class)
        };
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let recs = recs.new_record(vals! {"name": "/", "move_type": "out_invoice"}, None, None).await.unwrap();
        let suffix = super::util::call_value(&recs, "_get_sequence_suffix", &[], &Object::new()).await.unwrap();
        assert_eq!(suffix, v!(""));
        // name = False → '' as well
        let recs = Records::new(recs.env().clone(), Arc::clone(&class), vec![Id::Db(2)]);
        let recs = recs.new_record(vals! {"name": false, "move_type": "out_invoice"}, None, None).await.unwrap();
        let suffix = super::util::call_value(&recs, "_get_sequence_suffix", &[], &Object::new()).await.unwrap();
        assert_eq!(suffix, v!(""));
    }

    #[tokio::test]
    async fn test_get_sequence_suffix_needs_a_sequence_mixin_call_for_real_names() {
        // a real name goes through `_get_sequence_format_param` (sequence.mixin,
        // unit account-mdl-res_currency): absent from the fixture registry, the
        // dynamic call fails instead of silently returning ''
        let (env, class) = test_env_with_move_type();
        let mut field = FieldDef::char("name");
        field.setup_attrs("account.move", "name");
        let mut class = (*class).clone();
        class.fields.insert("name".to_string(), field);
        let class = Arc::new(class);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let recs = recs.new_record(vals! {"name": "INV/2026/00001", "move_type": "out_invoice"}, None, None).await.unwrap();
        assert!(super::util::call_value(&recs, "_get_sequence_suffix", &[], &Object::new()).await.is_err());
    }

    #[tokio::test]
    async fn test_is_draft_disabled_reads_need_cancel_request() {
        let (env, class) = test_env_with_move_type();
        let mut field = FieldDef::boolean("need_cancel_request");
        field.setup_attrs("account.move", "need_cancel_request");
        let mut class = (*class).clone();
        class.fields.insert("need_cancel_request".to_string(), field);
        let class = Arc::new(class);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let recs = recs.new_record(vals! {"need_cancel_request": true, "move_type": "out_invoice"}, None, None).await.unwrap();
        assert!(super::util::call_bool(&recs, "_is_draft_disabled", &[], &Object::new()).await.unwrap());
        let recs = recs.new_record(vals! {"need_cancel_request": false, "move_type": "out_invoice"}, None, None).await.unwrap();
        assert!(!super::util::call_bool(&recs, "_is_draft_disabled", &[], &Object::new()).await.unwrap());
    }

    #[tokio::test]
    async fn test_get_fields_to_detach_is_the_python_list() {
        let recs = move_of_type("out_invoice").await;
        let fields = super::util::call_value(&recs, "_get_fields_to_detach", &[], &Object::new()).await.unwrap();
        assert_eq!(fields, v!(["invoice_pdf_report_file"]));
    }
}
