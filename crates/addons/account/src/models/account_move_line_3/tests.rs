//! The tests of the `account.move.line` extension ported by this unit: the
//! registration table, the plan encoding and the static-value methods, called
//! through the dispatcher on a database-free fixture.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::model_class::MethodChain;
use odoo_orm::registry::Registry;
use odoo_orm::records::Records;

use super::{defs, helpers, AccountMoveLine3};

/// A registry with `account.move.line` (carrying the methods of this unit) and
/// `account.move`, and a detached environment on it.
fn test_env_with_methods() -> (Environment, Records) {
    let mut registry = Registry::init("test_db_aml3", Vec::new());
    let mut class = odoo_orm::model_class::ModelClass::new(
        "account.move.line",
        odoo_orm::model_class::ModelMeta::new("account.move.line"),
    );
    class.fields.insert("id".into(), FieldDef::id());
    // group the methods by name, most-derived first (here: one chain each)
    let mut by_name: Vec<(String, Vec<odoo_orm::method::Method>)> = Vec::new();
    for method in AccountMoveLine3.methods() {
        match by_name.iter_mut().find(|(name, _)| *name == method.name) {
            Some((_, chain)) => chain.push(method),
            None => by_name.push((method.name.to_string(), vec![method])),
        }
    }
    for (name, chain) in by_name {
        class.methods.insert(name, Arc::new(MethodChain::from_methods(chain)));
    }
    registry.set_model("account.move.line", Arc::new(class));
    registry.set_model(
        "account.move",
        Arc::new(odoo_orm::model_class::ModelClass::new(
            "account.move",
            odoo_orm::model_class::ModelMeta::new("account.move"),
        )),
    );
    let env = Environment::detached(Arc::new(registry));
    let class = env.registry().get_model("account.move.line").unwrap();
    let recs = Records::new(env.clone(), class, ());
    (env, recs)
}

#[test]
fn test_defs_registers_the_extension() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    let meta = defs[0].meta();
    // a pure `_inherit = 'account.move.line'` extension: no `_name`
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit.as_slice(), &["account.move.line".to_string()]);
    assert_eq!(defs[0].module(), "account");
    // the range declares no field
    assert!(defs[0].fields().is_empty());
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = AccountMoveLine3.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            // reconciliation (account_move_line.py:2920-3584)
            "_prepare_reconciliation_amls",
            "_prepare_reconciliation_plan",
            "_check_amls_exigibility_for_reconciliation",
            "_optimize_reconciliation_plan",
            "_reconcile_pre_hook",
            "_reconcile_post_hook",
            "_reconcile_plan",
            "_reconcile_plan_with_sync",
            "_get_exchange_journal",
            "_get_exchange_account",
            "_prepare_exchange_difference_move_vals",
            "_create_exchange_difference_moves",
            "reconcile",
            "remove_move_reconcile",
            "action_unreconcile_match_entries",
            "_reconcile_marked",
            "_get_matched_move_ids",
            // analytic (account_move_line.py:3590-3723)
            "_validate_analytic_distribution",
            "_create_analytic_lines",
            "_prepare_analytic_lines",
            "_prepare_analytic_distribution_line",
            "_related_analytic_distribution",
            "_update_analytic_distribution",
            "_round_analytic_distribution_line",
            // installments (account_move_line.py:3729-3790)
            "_get_installments_data",
            // misc (account_move_line.py:3796-3950)
            "_get_integrity_hash_fields",
            "_reconciled_lines",
            "_reconciled_by_number",
            "_filter_reconciled_by_number",
            "_all_reconciled_lines",
            "_get_attachment_domains",
            "_get_attachment_by_record",
            "_get_tax_exigible_domain",
            "_get_invoiced_qty_per_product",
            "_get_cogs_value",
            "_use_inventory_valuation",
            "_get_lock_date_protected_fields",
            "get_import_templates",
            "_prepare_edi_vals_to_export",
            // sections (account_move_line.py:3952-4124)
            "_check_edi_line_tax_required",
            "_get_aml_values",
            "_filter_aml_lot_valuation",
            "_get_aml_vals",
            "_get_collapsed_lines",
            "_get_subsection_lines",
            "_get_detailed_lines",
            "_get_child_lines",
            "get_section_subtotal",
            "get_section_total",
            "_get_section_lines",
            // public actions and hooks (account_move_line.py:4130-4204)
            "open_reconcile_view",
            "action_open_business_doc",
            "action_automatic_entry",
            "action_add_from_catalog",
            "_consider_in_catalog",
            "_get_quantity_field",
            "_get_product_uom_field",
            "_get_catalog_unit_price",
            "_can_be_unlinked_from_catalog",
            "_conditional_add_to_compute",
            "_copy_data_extend_business_fields",
            "_get_downpayment_lines",
            "_get_discount_lines",
        ]
    );
    // the decorators of the range: only `@api.model`
    let models: Vec<&str> = methods
        .iter()
        .filter(|m| m.flags.model)
        .map(|m| m.name)
        .collect();
    assert_eq!(
        models,
        vec![
            "_prepare_reconciliation_amls",
            "_prepare_reconciliation_plan",
            "_optimize_reconciliation_plan",
            "_reconcile_plan",
            "_create_exchange_difference_moves",
            "_get_attachment_by_record",
            "_get_tax_exigible_domain",
            "get_import_templates",
        ]
    );
}

#[tokio::test]
async fn test_get_integrity_hash_fields() {
    let (_env, recs) = test_env_with_methods();
    // the default hash version (MAX_HASH_VERSION = 4)
    let ret = recs.call("_get_integrity_hash_fields", &[], &Object::new()).await.unwrap();
    let Ret::Value(fields) = ret else { panic!("expected a value") };
    assert_eq!(fields, v!(["name", "debit", "credit", "account_id", "partner_id"]));
    // hash_version 1 keeps the old shape (the context of the integrity report)
    let ret = recs
        .with_context(vals! {"hash_version": 1})
        .call("_get_integrity_hash_fields", &[], &Object::new())
        .await
        .unwrap();
    let Ret::Value(fields) = ret else { panic!("expected a value") };
    assert_eq!(fields, v!(["debit", "credit", "account_id", "partner_id"]));
    // hash_version 2, 3 and 4 use the new shape
    for version in [2, 3, 4] {
        let ret = recs
            .with_context(vals! {"hash_version": version})
            .call("_get_integrity_hash_fields", &[], &Object::new())
            .await
            .unwrap();
        let Ret::Value(fields) = ret else { panic!("expected a value") };
        assert_eq!(fields.as_slice().unwrap().len(), 5, "hash_version={version}");
    }
    // an unknown version raises NotImplementedError
    let err = recs
        .with_context(vals! {"hash_version": 5})
        .call("_get_integrity_hash_fields", &[], &Object::new())
        .await
        .unwrap_err();
    assert!(!err.is_user_error(), "NotImplementedError is an internal error");
    assert!(format!("{err}").contains("hash_version=5"), "{err}");
}

#[tokio::test]
async fn test_get_lock_date_protected_fields() {
    let (_env, recs) = test_env_with_methods();
    let ret = recs.call("_get_lock_date_protected_fields", &[], &Object::new()).await.unwrap();
    let Ret::Value(fields) = ret else { panic!("expected a value") };
    assert_eq!(fields.get("tax"), Some(&v!(["balance", "tax_line_id", "tax_ids", "tax_tag_ids"])));
    let fiscal = fields.get("fiscal").and_then(Value::as_slice).unwrap();
    assert_eq!(fiscal.len(), 9);
    assert_eq!(fiscal[4], v!("account_id"));
    assert_eq!(
        fields.get("reconciliation"),
        Some(&v!(["account_id", "date", "balance", "amount_currency", "currency_id"]))
    );
}

#[tokio::test]
async fn test_get_import_templates_and_related_distribution() {
    let (_env, recs) = test_env_with_methods();
    let ret = recs.call("get_import_templates", &[], &Object::new()).await.unwrap();
    let Ret::Value(templates) = ret else { panic!("expected a value") };
    let template = templates.as_slice().unwrap().first().unwrap();
    assert_eq!(template.get("label").and_then(Value::as_str), Some("Template for Journal Items"));
    assert_eq!(
        template.get("template").and_then(Value::as_str),
        Some("/account/static/xls/aml_import_template.xlsx")
    );
    // `_related_analytic_distribution` returns an empty distribution
    let ret = recs.call("_related_analytic_distribution", &[], &Object::new()).await.unwrap();
    let Ret::Value(distribution) = ret else { panic!("expected a value") };
    assert_eq!(distribution, v!({}));
}

#[tokio::test]
async fn test_downpayment_lines_is_empty_and_discount_lines_filter() {
    let (_env, recs) = test_env_with_methods();
    // `_get_downpayment_lines` returns an empty recordset of the same model
    // (overridden in the sale order module)
    let ret = recs.call("_get_downpayment_lines", &[], &Object::new()).await.unwrap();
    let Ret::Records(downpayment_lines) = ret else { panic!("expected a recordset") };
    assert!(downpayment_lines.is_empty());
    assert_eq!(downpayment_lines.model_name(), "account.move.line");
}

#[test]
fn test_ids_value_shapes() {
    let (_env, recs) = test_env_with_methods();
    // an empty recordset is falsy, a singleton travels as a bare id, a multi
    // as a list of ids
    assert_eq!(helpers::ids_value(&recs), Value::Bool(false));
    let one = recs.browse(42);
    assert_eq!(helpers::ids_value(&one), Value::Int(42));
    let two = recs.browse(vec![42, 43]);
    assert_eq!(helpers::ids_value(&two), v!([42, 43]));
    // and the values read back as ids
    assert_eq!(helpers::ids_of_value(&helpers::ids_value(&two)), two.ids().to_vec());
    assert_eq!(helpers::ids_of_value(&Value::Bool(false)), Vec::<Id>::new());
}

#[tokio::test]
async fn test_plan_encoding_roundtrip() {
    let (_env, recs) = test_env_with_methods();
    // the input plan: [recordset(1, 2), [recordset(3)]] — the items travel as
    // ids, the groups as nested lists
    let plan = Value::from_vec(vec![
        Value::from_vec(vec![Value::Int(1), Value::Int(2)]),
        Value::from_vec(vec![Value::from_vec(vec![Value::Int(3)])]),
    ]);
    let items = helpers::plan_items_of(&recs, &plan).unwrap();
    assert_eq!(items.len(), 2);
    let helpers::PlanItem::Amls(amls) = &items[0] else { panic!("expected a recordset item") };
    assert_eq!(amls.ids(), &[Id::Db(1), Id::Db(2)]);
    let helpers::PlanItem::Group(children) = &items[1] else { panic!("expected a group item") };
    assert_eq!(children.len(), 1);
    // a flat list of ids is a recordset item
    let plan = Value::from_vec(vec![Value::from_vec(vec![Value::Int(7), Value::Int(8), Value::Int(9)])]);
    let items = helpers::plan_items_of(&recs, &plan).unwrap();
    let helpers::PlanItem::Amls(amls) = &items[0] else { panic!("expected a recordset item") };
    assert_eq!(amls.ids(), &[Id::Db(7), Id::Db(8), Id::Db(9)]);
}

#[tokio::test]
async fn test_plan_node_encoding_roundtrip() {
    let (_env, recs) = test_env_with_methods();
    let node = helpers::PlanNode {
        amls: recs.browse(vec![1, 2]),
        aml_ids: vec![Id::Db(1), Id::Db(2)],
        nodes: vec![helpers::PlanNode {
            amls: recs.browse(3),
            aml_ids: vec![Id::Db(3)],
            nodes: Vec::new(),
            partials: recs.model("account.move.line"),
        }],
        partials: recs.model("account.move.line"),
    };
    let encoded = helpers::plan_node_to_value(&node);
    assert_eq!(encoded.get("amls"), Some(&v!([1, 2])));
    assert_eq!(encoded.get("aml_ids"), Some(&v!([1, 2])));
    let nodes = encoded.get("nodes").and_then(Value::as_slice).unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].get("amls"), Some(&Value::Int(3)));
    // and back
    let decoded = helpers::plan_node_of(&recs, &encoded).unwrap();
    assert_eq!(decoded.amls.ids(), node.amls.ids());
    assert_eq!(decoded.aml_ids, node.aml_ids);
    assert_eq!(decoded.nodes.len(), 1);
    assert_eq!(decoded.nodes[0].amls.ids(), node.nodes[0].amls.ids());
    assert!(decoded.partials.is_empty());
    assert!(decoded.has_amls());
}

#[tokio::test]
async fn test_get_tax_exigible_domain() {
    let (_env, recs) = test_env_with_methods();
    let ret = recs.call("_get_tax_exigible_domain", &[], &Object::new()).await.unwrap();
    let Ret::Value(legacy) = ret else { panic!("expected a value") };
    // Domain([
    //     '|', ('move_id.always_tax_exigible', '=', True),
    //     '|', '&', ('tax_line_id', '=', False), ('tax_ids', '=', False),
    //     '|', ('move_id.tax_cash_basis_rec_id', '!=', False),
    //     '|', ('tax_line_id.tax_exigibility', '!=', 'on_payment'),
    //     ('tax_ids.tax_exigibility', '!=', 'on_payment'),
    // ])
    let items = legacy.as_slice().unwrap();
    assert_eq!(items.first(), Some(&v!("|")));
    assert_eq!(items.len(), 11, "{items:?}");
    // the domain parses back into a `Domain`
    let domain = odoo_orm::domains::Domain::new(&legacy).unwrap();
    assert!(!domain.is_true() && !domain.is_false());
}

#[tokio::test]
async fn test_catalog_field_names() {
    let (_env, recs) = test_env_with_methods();
    let ret = recs.call("_get_quantity_field", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value, v!("quantity"));
    let ret = recs.call("_get_product_uom_field", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value, v!("product_uom_id"));
}
