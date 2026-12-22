//! Tests of this unit (no database needed): the extension meta, the method
//! registration table, the pure helpers of the name search, the
//! `str(dict)` round-trip of the tracking strings and the taxes computation
//! engine exercised on a fixture registry (`Registry::init` +
//! `Environment::null_cursor`, the cached Db-id records carry the field
//! values).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldArgs, FieldDef, FloatDigits};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::registry::Registry;
use odoo_orm::records::Records;

use super::compute::{parse_repartition_lines_str, py_dict_repr};
use super::model::AccountTax;
use super::name_search::parse_name_search;
use super::{call_value, split_every, TYPE_TAX_USE};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A minimal `account.tax` registry exercising the methods of this unit
/// without a database (the null cursor executes every statement successfully
/// and returns no rows).
fn fixture_env() -> (Environment, Arc<ModelClass>) {
    let mut registry = Registry::init("test_db_account_tax_2", Vec::new());
    let mut class = ModelClass::new("account.tax", ModelMeta::new("account.tax"));
    class.fields.insert("id".into(), FieldDef::id());
    // every field the unit declares, exactly as the ModelDef describes them,
    // set up like the registry composition does (the setup gives each field
    // its model name and derives store/readonly/copy)
    for mut field in AccountTax.fields() {
        field.setup_attrs("account.tax", &field.name.clone());
        class.fields.insert(field.name.clone(), field);
    }
    // the log-access columns the field writes stamp
    class.fields.insert("create_uid".into(), FieldDef::many2one("create_uid", "res.users"));
    class.fields.insert("write_uid".into(), FieldDef::many2one("write_uid", "res.users"));
    class.fields.insert("create_date".into(), FieldDef::datetime("create_date"));
    class.fields.insert("write_date".into(), FieldDef::datetime("write_date"));
    install_methods(&mut class);
    registry.set_model("account.tax", Arc::new(class.clone()));

    // the comodels the helpers navigate to (`product.product` / `uom.uom` are
    // only browsed empty by the evaluation-context helpers)
    registry.set_model(
        "product.product",
        Arc::new(ModelClass::new("product.product", ModelMeta::new("product.product"))),
    );
    registry.set_model("uom.uom", Arc::new(ModelClass::new("uom.uom", ModelMeta::new("uom.uom"))));
    registry.set_model(
        "account.tax.group",
        Arc::new(ModelClass::new("account.tax.group", ModelMeta::new("account.tax.group"))),
    );
    registry.set_model(
        "account.tax.repartition.line",
        Arc::new(ModelClass::new(
            "account.tax.repartition.line",
            ModelMeta::new("account.tax.repartition.line"),
        )),
    );
    // the comodels the fixture fields navigate to and the log-access columns
    // the field writes stamp
    let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
    company.fields.insert("id".into(), FieldDef::id());
    company.fields.insert("name".into(), FieldDef::char("name"));
    company.fields.insert("root_id".into(), FieldDef::many2one("root_id", "res.company"));
    company.fields.insert(
        "account_fiscal_country_id".into(),
        FieldDef::many2one("account_fiscal_country_id", "res.country"),
    );
    company.fields.insert("country_id".into(), FieldDef::many2one("country_id", "res.country"));
    company.fields.insert("create_uid".into(), FieldDef::many2one("create_uid", "res.users"));
    company.fields.insert("write_uid".into(), FieldDef::many2one("write_uid", "res.users"));
    company.fields.insert("create_date".into(), FieldDef::datetime("create_date"));
    company.fields.insert("write_date".into(), FieldDef::datetime("write_date"));
    install_methods(&mut company);
    registry.set_model("res.company", Arc::new(company));
    let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
    users.fields.insert("id".into(), FieldDef::id());
    users.fields.insert("name".into(), FieldDef::char("name"));
    install_methods(&mut users);
    registry.set_model("res.users", Arc::new(users));
    registry.set_model("res.country", Arc::new(ModelClass::new("res.country", ModelMeta::new("res.country"))));
    // `ir.default` — consulted by the field fetches; the stub returns no
    // defaults (the base addon provides the real model)
    let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
    install_methods(&mut ir_default);
    ir_default.methods.insert(
        "_get_model_defaults".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", empty_model_defaults)])),
    );
    registry.set_model("ir.default", Arc::new(ir_default));
    // `res.currency` — the `compare_amounts` stub of the fixture (the real one
    // belongs to unit base-res-currency)
    let mut currency = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
    currency.methods.insert(
        "compare_amounts".into(),
        Arc::new(MethodChain::from_methods(vec![Method::new("compare_amounts", compare_amounts_stub)])),
    );
    registry.set_model("res.currency", Arc::new(currency));

    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("account.tax").unwrap();
    (env, class)
}

/// The BaseModel method chains plus this unit's methods, most-derived first,
/// so that `super()` reaches the base implementations.
fn install_methods(class: &mut ModelClass) {
    let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
    for method in odoo_orm::models::base_model_methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for method in AccountTax.methods() {
        chains.entry(method.name.to_string()).or_default().insert(0, method);
    }
    for (name, methods) in chains {
        class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
    }
}

method! {
    /// The `ir.default._get_model_defaults` stub: no model defaults.
    pub async fn empty_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// The `res.currency.compare_amounts` stub: `(a > b) - (a < b)`.
    pub async fn compare_amounts_stub(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let amount1: f64 = p.get("amount1", 0.0)?;
        let amount2: f64 = p.get("amount2", 0.0)?;
        p.done()?;
        Ok(Ret::Value(Value::Int((amount1 > amount2) as i64 - (amount1 < amount2) as i64)))
    }
}

/// A `account.tax` record with ``id`` carrying ``values`` in the cache (the
/// null cursor never fetches, so the cache is the only source of values).
async fn cached_tax(env: &Environment, class: &Arc<ModelClass>, id: i64, values: Object) -> Records {
    let tax = Records::new(env.clone(), class.clone(), vec![odoo_orm::identifiers::Id::Db(id)]);
    tax.update_cache(values, false).await.expect("cache update");
    tax
}

/// A helper building the values of a plain tax.
fn tax_values(sequence: i64, amount_type: &str, amount: f64) -> Object {
    vals! {
        "name": format!("tax {sequence}"),
        "sequence": sequence,
        "amount_type": amount_type,
        "amount": amount,
        "include_base_amount": false,
        "is_base_affected": true,
        "has_negative_factor": false,
        "price_include_override": Value::Bool(false),
        "company_price_include": Value::Bool(false),
    }
}

// ---------------------------------------------------------------------------
// The ModelDef description
// ---------------------------------------------------------------------------

#[test]
fn test_meta_is_a_pure_extension() {
    let tax = AccountTax;
    assert_eq!(tax.module(), "account");
    let meta = tax.meta();
    // the port of this unit is the pure extension the task describes; the
    // defining `_name = 'account.tax'` part is the integrator's (see the
    // status file)
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["account.tax".to_string()]);
}

#[test]
fn test_defs_lists_the_extension() {
    let defs = super::defs();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].meta().name, None);
    assert_eq!(defs[0].meta().inherit, vec!["account.tax".to_string()]);
}

#[test]
fn test_fields_are_declared_like_the_python_range() {
    let fields = AccountTax.fields();
    assert_eq!(fields.len(), 40);
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "name",
            "type_tax_use",
            "tax_scope",
            "amount_type",
            "fiscal_position_ids",
            "original_tax_ids",
            "replacing_tax_ids",
            "display_alternative_taxes_field",
            "is_domestic",
            "active",
            "company_id",
            "children_tax_ids",
            "sequence",
            "amount",
            "description",
            "invoice_label",
            "tax_label",
            "price_include",
            "company_price_include",
            "price_include_override",
            "include_base_amount",
            "is_base_affected",
            "analytic",
            "tax_group_id",
            "hide_tax_exigibility",
            "tax_exigibility",
            "cash_basis_transition_account_id",
            "invoice_repartition_line_ids",
            "refund_repartition_line_ids",
            "repartition_line_ids",
            "country_id",
            "country_code",
            "company_country_code",
            "is_used",
            "repartition_lines_str",
            "invoice_legal_notes",
            "has_negative_factor",
            "non_deductible_amount",
            "account_move_line_ids",
            "account_reconcile_model_line_ids",
        ]
    );
    let by_name = |name: &str| fields.iter().find(|field| field.name == name).expect("field declared");
    // spot checks against the Python declarations
    let amount = by_name("amount");
    assert_eq!(amount.required, Some(true));
    assert!(matches!(&amount.args, FieldArgs::Float { digits: Some(FloatDigits::Pair(16, 4)), min_display_digits: None }));
    let is_domestic = by_name("is_domestic");
    assert_eq!(is_domestic.compute.as_ref().and_then(|spec| spec.as_name()), Some("_compute_is_domestic"));
    assert_eq!(is_domestic.store, Some(true));
    assert_eq!(is_domestic.precompute, Some(true));
    let price_include = by_name("price_include");
    assert_eq!(price_include.search.as_ref().and_then(|spec| spec.as_name()), Some("_search_price_include"));
    let original = by_name("original_tax_ids");
    assert!(matches!(&original.args, FieldArgs::Many2many { relation, column1, column2, .. }
        if relation.as_deref() == Some("account_tax_alternatives")
            && column1.as_deref() == Some("dest_tax_id")
            && column2.as_deref() == Some("src_tax_id")));
    // the related fields
    assert_eq!(by_name("company_price_include").related.as_deref(), Some("company_id.account_price_include"));
    assert_eq!(by_name("country_code").related.as_deref(), Some("country_id.code"));
    // the one2many domains
    let invoice_lines = by_name("invoice_repartition_line_ids");
    assert_eq!(invoice_lines.store, Some(true));
}

#[test]
fn test_methods_are_registered_in_python_order() {
    let names: Vec<&str> = AccountTax.methods().iter().map(|method| method.name).collect();
    assert_eq!(
        names,
        vec![
            // constraints (account_tax.py:219-260)
            "_constrains_name",
            "validate_tax_group_id",
            "_check_default_taxes",
            // name_search rewriting (account_tax.py:262)
            "name_search",
            // computed fields (account_tax.py:283-479)
            "_compute_country_id",
            "_compute_tax_group_id",
            "_inverse_tax_group_id",
            "_compute_price_include",
            "_search_price_include",
            "_compute_is_domestic",
            "_compute_display_alternative_taxes_field",
            "_compute_is_used",
            "_compute_repartition_lines_str",
            "_message_log_repartition_lines",
            "_track_execute",
            "_compute_invoice_repartition_line_ids",
            "_compute_refund_repartition_line_ids",
            "_compute_has_negative_factor",
            // search rewriting (account_tax.py:481-520)
            "_parse_name_search",
            "_search",
            // constraints on the repartition lines (account_tax.py:522-596)
            "_check_repartition_lines",
            "_validate_repartition_lines",
            "_check_children_scope",
            "_check_company_consistency",
            // crud (account_tax.py:598-652)
            "_sanitize_vals",
            "create",
            "write",
            // display name and labels (account_tax.py:654-706)
            "_compute_display_name",
            "_compute_tax_label",
            "_compute_non_deductible_amount",
            "onchange_amount_type",
            "onchange_price_include",
            // taxes computation (account_tax.py:713-1392)
            "_eval_taxes_computation_prepare_product_fields",
            "_eval_taxes_computation_prepare_product_default_values",
            "_eval_taxes_computation_prepare_product_values",
            "_eval_taxes_computation_turn_to_product_values",
            "_eval_taxes_computation_prepare_product_uom_fields",
            "_eval_taxes_computation_prepare_product_uom_default_values",
            "_eval_taxes_computation_prepare_product_uom_values",
            "_eval_taxes_computation_turn_to_product_uom_values",
            "_flatten_taxes_and_sort_them",
            "_is_price_included",
            "_batch_for_taxes_computation",
            "_propagate_extra_taxes_base",
            "_eval_tax_amount_fixed_amount",
            "_eval_tax_amount_price_included",
            "_eval_tax_amount_price_excluded",
            "_get_tax_details",
            "_adapt_price_unit_to_another_taxes",
            // base line helpers (account_tax.py:1398-1549)
            "_export_base_line_extra_tax_data",
            "_import_base_line_extra_tax_data",
            "_reverse_quantity_base_line_extra_tax_data",
            "_turn_base_line_is_refund_flag_off",
        ]
    );
    let methods = AccountTax.methods();
    // the @api.model decorators
    let model_methods: Vec<&str> = methods.iter().filter(|m| m.flags.model).map(|m| m.name).collect();
    assert_eq!(
        model_methods,
        vec![
            "name_search",
            "_search",
            "create",
            "_eval_taxes_computation_prepare_product_default_values",
            "_eval_taxes_computation_prepare_product_values",
            "_eval_taxes_computation_prepare_product_uom_default_values",
            "_eval_taxes_computation_prepare_product_uom_values",
            "_adapt_price_unit_to_another_taxes",
            "_export_base_line_extra_tax_data",
            "_import_base_line_extra_tax_data",
            "_reverse_quantity_base_line_extra_tax_data",
        ]
    );
    // the @api.constrains decorators
    let constrains: Vec<(&str, Vec<&str>)> = methods
        .iter()
        .filter(|m| !m.flags.constrains.is_empty())
        .map(|m| (m.name, m.flags.constrains.iter().map(String::as_str).collect::<Vec<_>>()))
        .collect();
    assert_eq!(
        constrains,
        vec![
            ("_constrains_name", vec!["company_id", "name", "type_tax_use", "tax_scope", "country_id"]),
            ("validate_tax_group_id", vec!["tax_group_id"]),
            ("_check_default_taxes", vec!["type_tax_use", "company_id"]),
            (
                "_validate_repartition_lines",
                vec!["invoice_repartition_line_ids", "refund_repartition_line_ids", "repartition_line_ids"]
            ),
            ("_check_children_scope", vec!["children_tax_ids", "type_tax_use"]),
            ("_check_company_consistency", vec!["company_id"]),
        ]
    );
    // the @api.onchange decorators
    let onchanges: Vec<(&str, Vec<&str>)> = methods
        .iter()
        .filter(|m| !m.flags.onchange.is_empty())
        .map(|m| (m.name, m.flags.onchange.iter().map(String::as_str).collect::<Vec<_>>()))
        .collect();
    assert_eq!(
        onchanges,
        vec![
            ("onchange_amount_type", vec!["amount_type"]),
            ("onchange_price_include", vec!["price_include"]),
        ]
    );
    // the depends of the computes
    let display_name = methods.iter().find(|m| m.name == "_compute_display_name").unwrap();
    assert_eq!(display_name.flags.depends, vec!["type_tax_use", "tax_scope"]);
    assert_eq!(display_name.flags.depends_context, vec!["append_fields", "formatted_display_name"]);
    let create = methods.iter().find(|m| m.name == "create").unwrap();
    assert!(create.flags.create_multi);
    let name_search = methods.iter().find(|m| m.name == "name_search").unwrap();
    assert!(name_search.flags.model && name_search.flags.readonly);
}

#[test]
fn test_type_tax_use_transcription() {
    // account_tax.py:16-20, the constant of unit account-mdl-account_tax
    assert_eq!(
        TYPE_TAX_USE,
        &[("sale", "Sales"), ("purchase", "Purchases"), ("none", "None")]
    );
}

// ---------------------------------------------------------------------------
// The pure helpers
// ---------------------------------------------------------------------------

#[test]
fn test_split_every() {
    assert_eq!(split_every::<i64>(3, Vec::new()), Vec::<Vec<i64>>::new());
    assert_eq!(split_every(3, 0..7), vec![vec![0, 1, 2], vec![3, 4, 5], vec![6]]);
    assert_eq!(split_every(100, 0..2), vec![vec![0, 1]]);
}

#[test]
fn test_parse_name_search() {
    // the Technical lines of the docstring (the trailing `%` shown there is
    // not produced by the code; see the porting note on `parse_name_search`)
    assert_eq!(parse_name_search("0EUM"), "0%E%U%M");
    assert_eq!(parse_name_search("21M"), "2%1%M");
    assert_eq!(parse_name_search("21\" M\""), "2%1% M%");
    assert_eq!(parse_name_search("21\" M\"co"), "2%1% M%c%o");
    // the `%` of a quoted part is escaped to `_`, so that it matches itself
    assert_eq!(parse_name_search("21\"% M\""), "2%1%_ M%");
    assert_eq!(parse_name_search(""), "");
    // the Examples lines: what `21M` matches
    for label in ["21% M", "21% EU M", "21% M.Cocont", "21% EX M"] {
        let pattern = parse_name_search("21M");
        assert!(like_matches(&pattern, label), "{pattern} should match {label}");
    }
    // `21" M"` matches `21% M` and `21% M.Cocont` (the docstring examples; by
    // plain SQL LIKE semantics `21% EU M` matches the pattern as well)
    let pattern = parse_name_search("21\" M\"");
    assert!(like_matches(&pattern, "21% M"));
    assert!(like_matches(&pattern, "21% M.Cocont"));
}

/// The SQL `LIKE` semantics the parsed pattern is used with: the search
/// operators are `ilike`-shaped, the pattern is wrapped in `%` wildcards.
fn like_matches(pattern: &str, value: &str) -> bool {
    like_match_inner(format!("%{pattern}%").as_bytes(), value.as_bytes())
}

fn like_match_inner(pattern: &[u8], value: &[u8]) -> bool {
    match pattern.first() {
        // `%` matches any sequence of characters, including the empty one
        Some(b'%') => (0..=value.len()).any(|take| like_match_inner(&pattern[1..], &value[take..])),
        Some(p) => match value.first() {
            Some(v) if p == v => like_match_inner(&pattern[1..], &value[1..]),
            _ => false,
        },
        None => value.is_empty(),
    }
}

#[tokio::test]
async fn test_parse_name_search_registered() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let ret = recs.call("_parse_name_search", &[v!("0EUM")], &Object::new()).await.unwrap();
    assert_eq!(call_value(ret), v!("0%E%U%M"));
}

#[test]
fn test_preprocess_name_conditions() {
    // `_search` rewrites only the like/ilike conditions on name/display_name
    let domain = v!([
        v!(["name", "ilike", "21\" M\""]),
        "!",
        v!(["display_name", "like", "VAT 0"]),
        v!(["company_id", "=", 1]),
        v!(["type_tax_use", "ilike", 42]),
    ]);
    let rewritten = super::name_search::preprocess_name_conditions(&domain);
    assert_eq!(
        rewritten,
        v!([
            v!(["name", "ilike", "2%1% M%"]),
            "!",
            v!(["display_name", "like", "V%A%T%0"]),
            v!(["company_id", "=", 1]),
            v!(["type_tax_use", "ilike", 42]),
        ])
    );
}

#[test]
fn test_py_dict_repr_round_trip() {
    // `str({('invoice', 1): {...}})` and its `ast.literal_eval` stand-in
    let info = vec![
        (
            ("invoice".to_string(), 1),
            vals! {
                "Factor Percent": 100.0,
                "Account": "None",
                "Tax Grids": v!([]),
                "Use in tax closing": "True",
            },
        ),
        (
            ("refund".to_string(), 2),
            vals! {
                "Factor Percent": -50.0,
                "Account": "Taxes received",
                "Tax Grids": v!([" vat 21%"]),
                "Use in tax closing": "False",
            },
        ),
    ];
    let rendered = py_dict_repr(&info);
    assert_eq!(
        rendered,
        "{('invoice', 1): {'Factor Percent': 100.0, 'Account': 'None', 'Tax Grids': [], \
         'Use in tax closing': 'True'}, ('refund', 2): {'Factor Percent': -50.0, \
         'Account': 'Taxes received', 'Tax Grids': [' vat 21%'], 'Use in tax closing': 'False'}}"
    );
    let parsed = parse_repartition_lines_str(&rendered).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].0, ("invoice".to_string(), 1));
    assert_eq!(parsed[0].1.get("Factor Percent").and_then(Value::as_f64), Some(100.0));
    assert_eq!(parsed[1].1.get("Account").and_then(Value::as_str), Some("Taxes received"));
    assert_eq!(
        parsed[1].1.get("Tax Grids").and_then(Value::as_slice).map(<[Value]>::to_vec),
        Some(vec![v!(" vat 21%")])
    );
    // the empty dict of a tax without repartition lines
    let empty = py_dict_repr(&[]);
    assert_eq!(empty, "{}");
    assert!(parse_repartition_lines_str(&empty).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// The taxes computation engine
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_flatten_taxes_and_sort_them() {
    let (env, class) = fixture_env();
    // B([A, D]) with sequence 1, E with sequence 2: the group is replaced by
    // its children, ordered by (sequence, id)
    let group = cached_tax(&env, &class, 1, tax_values(1, "group", 0.0)).await;
    let a = cached_tax(&env, &class, 2, tax_values(1, "percent", 21.0)).await;
    let d = cached_tax(&env, &class, 3, tax_values(2, "percent", 6.0)).await;
    let e = cached_tax(&env, &class, 4, tax_values(2, "fixed", 1.0)).await;
    let children = group.model("account.tax").browse([a.id().unwrap(), d.id().unwrap()]);
    // children_tax_ids in cache
    group
        .update_cache(vals! {"children_tax_ids": super::ids_value_list(&children)}, false)
        .await
        .unwrap();
    let taxes = group.model("account.tax").browse([group.id().unwrap(), e.id().unwrap()]);
    let (sorted_taxes, group_per_tax) = super::tax_computation::flatten_taxes_and_sort_them(&taxes).await.unwrap();
    let ids: Vec<i64> = sorted_taxes.ids().iter().filter_map(|id| id.as_i64()).collect();
    assert_eq!(ids, vec![2, 3, 4]); // A, D, E — the group itself is not kept
    assert_eq!(group_per_tax.len(), 2);
    assert_eq!(group_per_tax[0].0.as_i64(), Some(2)); // A
    assert_eq!(group_per_tax[0].1.ids(), group.ids()); // its parent is the group
    assert_eq!(group_per_tax[1].0.as_i64(), Some(3)); // D
    let _ = e;
}

#[tokio::test]
async fn test_is_price_included_matrix() {
    let (env, class) = fixture_env();
    let falsy = Value::Bool(false);
    // a negative-factor tax is never price included
    let negative = cached_tax(&env, &class, 1, {
        let mut values = tax_values(1, "percent", 21.0);
        values.insert("has_negative_factor".to_string(), v!(true));
        values
    })
    .await;
    assert!(!super::tax_computation::is_price_included(&negative, &falsy, &falsy).await.unwrap());
    // `has_negative_factor` wins even over the special modes (Python checks it
    // first)
    assert!(!super::tax_computation::is_price_included(&negative, &falsy, &v!("total_included")).await.unwrap());
    // the special modes win over everything
    let normal = cached_tax(&env, &class, 2, {
        let mut values = tax_values(1, "percent", 21.0);
        values.insert("price_include".to_string(), v!(true));
        values
    })
    .await;
    assert!(super::tax_computation::is_price_included(&normal, &falsy, &v!("total_included")).await.unwrap());
    assert!(!super::tax_computation::is_price_included(&normal, &falsy, &v!("total_excluded")).await.unwrap());
    // `None` is not `False` in the `in (False, ...)` tests: with special_mode
    // None the tax falls back to its own configuration
    assert!(super::tax_computation::is_price_included(&normal, &falsy, &Value::Null).await.unwrap());
    // the override wins over the document mode and the computed field
    let overridden = cached_tax(&env, &class, 3, {
        let mut values = tax_values(1, "percent", 21.0);
        values.insert("price_include_override".to_string(), v!("tax_excluded"));
        values
    })
    .await;
    assert!(!super::tax_computation::is_price_included(&overridden, &v!("tax_included"), &falsy).await.unwrap());
    let overridden_in = cached_tax(&env, &class, 4, {
        let mut values = tax_values(1, "percent", 21.0);
        values.insert("price_include_override".to_string(), v!("tax_included"));
        values
    })
    .await;
    assert!(super::tax_computation::is_price_included(&overridden_in, &falsy, &falsy).await.unwrap());
    // the document mode decides when the tax has no override and does not
    // compute price_include itself
    let plain = cached_tax(&env, &class, 5, tax_values(1, "percent", 21.0)).await;
    assert!(super::tax_computation::is_price_included(&plain, &v!("tax_included"), &falsy).await.unwrap());
    assert!(!super::tax_computation::is_price_included(&plain, &v!("tax_excluded"), &falsy).await.unwrap());
    // without any of them: the computed `price_include`
    assert!(!super::tax_computation::is_price_included(&plain, &falsy, &falsy).await.unwrap());
}

#[tokio::test]
async fn test_batch_for_taxes_computation() {
    let (env, class) = fixture_env();
    let falsy = Value::Bool(false);
    // A: price-excluded, affected by previous taxes; B: price-excluded
    // affecting the base of the subsequent taxes -> two batches, B first
    let a = cached_tax(&env, &class, 1, tax_values(1, "percent", 21.0)).await;
    let mut b_values = tax_values(2, "percent", 10.0);
    b_values.insert("include_base_amount".to_string(), v!(true));
    b_values.insert("is_base_affected".to_string(), v!(false));
    let b = cached_tax(&env, &class, 2, b_values).await;
    let taxes = a.model("account.tax").browse([a.id().unwrap(), b.id().unwrap()]);
    let results =
        super::tax_computation::batch_for_taxes_computation(&taxes, &falsy, &falsy, &falsy).await.unwrap();
    assert_eq!(results.sorted_taxes.ids(), taxes.ids());
    assert_eq!(results.batch_per_tax.len(), 2);
    assert_eq!(results.batch_per_tax[0].0.as_i64(), Some(2));
    assert_eq!(results.batch_per_tax[0].1.ids(), vec![b.id().unwrap()]);
    assert_eq!(results.batch_per_tax[1].0.as_i64(), Some(1));
    assert_eq!(results.batch_per_tax[1].1.ids(), vec![a.id().unwrap()]);
    // two taxes with the same configuration share one batch (built reversed,
    // so both map to [B, A])
    let a2 = cached_tax(&env, &class, 3, tax_values(3, "percent", 5.0)).await;
    let taxes = a.model("account.tax").browse([a.id().unwrap(), a2.id().unwrap()]);
    let results =
        super::tax_computation::batch_for_taxes_computation(&taxes, &falsy, &falsy, &falsy).await.unwrap();
    assert_eq!(results.batch_per_tax.len(), 2);
    assert_eq!(results.batch_per_tax[0].1.ids().len(), 2);
    assert_eq!(results.batch_per_tax[1].1.ids(), results.batch_per_tax[0].1.ids());
    // a truthy filter_tax_function is a Python callable: refused
    let err = super::tax_computation::batch_for_taxes_computation(&taxes, &falsy, &v!(true), &falsy).await;
    assert!(err.is_err());
}

#[tokio::test]
async fn test_get_tax_details_percent_excluded() {
    let (env, class) = fixture_env();
    let falsy = Value::Bool(false);
    let tax = cached_tax(&env, &class, 1, tax_values(1, "percent", 21.0)).await;
    let details = super::tax_computation::get_tax_details(
        &tax, 100.0, 1.0, 0.01, "round_per_line", &falsy, &falsy, &falsy, &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    assert!((details.total_excluded - 100.0).abs() < 1e-9);
    assert!((details.total_included - 121.0).abs() < 1e-9);
    assert_eq!(details.taxes_data.len(), 1);
    let entry = &details.taxes_data[0];
    assert_eq!(entry.tax.ids(), tax.ids());
    assert!((entry.tax_amount - 21.0).abs() < 1e-9);
    assert!((entry.base_amount - 100.0).abs() < 1e-9);
    assert!(!entry.price_include);
    assert!(!entry.is_reverse_charge);
    // the registered form carries the recordsets as ids
    let ret = tax
        .call(
            "_get_tax_details",
            &[v!(100.0), v!(1.0)],
            &vals! {"precision_rounding": 0.01, "rounding_method": "round_per_line"},
        )
        .await
        .unwrap();
    let value = call_value(ret);
    assert!((value.get("total_included").and_then(Value::as_f64).unwrap() - 121.0).abs() < 1e-9);
    let taxes_data = value.get("taxes_data").and_then(Value::as_slice).unwrap();
    assert_eq!(taxes_data[0].get("tax").and_then(Value::as_slice).unwrap()[0].as_i64(), Some(1));
    assert_eq!(taxes_data[0].get("tax_amount").and_then(Value::as_f64), Some(21.0));
    assert_eq!(taxes_data[0].get("base_amount").and_then(Value::as_f64), Some(100.0));
}

#[tokio::test]
async fn test_get_tax_details_percent_included() {
    let (env, class) = fixture_env();
    let falsy = Value::Bool(false);
    let mut values = tax_values(1, "percent", 21.0);
    values.insert("price_include".to_string(), v!(true));
    let tax = cached_tax(&env, &class, 1, values).await;
    let details = super::tax_computation::get_tax_details(
        &tax, 121.0, 1.0, 0.01, "round_per_line", &falsy, &falsy, &falsy, &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    // 121 with a 21% price-included tax is the same as 100 + 21
    assert!((details.total_excluded - 100.0).abs() < 1e-9);
    assert!((details.total_included - 121.0).abs() < 1e-9);
    let entry = &details.taxes_data[0];
    assert!(entry.price_include);
    assert!((entry.tax_amount - 21.0).abs() < 1e-9);
    assert!((entry.base_amount - 100.0).abs() < 1e-9);
    // ... and the price-excluded computation is its inverse
    let details = super::tax_computation::get_tax_details(
        &tax, 100.0, 1.0, 0.01, "round_per_line", &falsy, &falsy, &v!("total_excluded"), &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    assert!((details.total_excluded - 100.0).abs() < 1e-9);
    assert!((details.total_included - 121.0).abs() < 1e-9);
}

#[tokio::test]
async fn test_get_tax_details_fixed_and_division() {
    let (env, class) = fixture_env();
    let falsy = Value::Bool(false);
    // fixed: sign * quantity * amount
    let fixed = cached_tax(&env, &class, 1, tax_values(1, "fixed", 5.0)).await;
    let details = super::tax_computation::get_tax_details(
        &fixed, 100.0, 2.0, 0.01, "round_per_line", &falsy, &falsy, &falsy, &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    assert!((details.taxes_data[0].tax_amount - 10.0).abs() < 1e-9);
    // total_excluded is the base of the first entry (raw_base = 100 * 2)
    assert!((details.total_excluded - 200.0).abs() < 1e-9);
    assert!((details.total_included - 210.0).abs() < 1e-9);
    // a negative price unit flips the sign of a fixed tax
    let details = super::tax_computation::get_tax_details(
        &fixed, -100.0, 2.0, 0.01, "round_per_line", &falsy, &falsy, &falsy, &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    assert!((details.taxes_data[0].tax_amount + 10.0).abs() < 1e-9);
    // division (Percentage Tax Included): raw * amount / 100 / (1 - total%)
    let division = cached_tax(&env, &class, 2, tax_values(1, "division", 10.0)).await;
    let details = super::tax_computation::get_tax_details(
        &division, 100.0, 1.0, 0.01, "round_per_line", &falsy, &falsy, &falsy, &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    // `round_per_line` rounds the tax amount on the 0.01 precision
    let expected = odoo_tools::float_utils::float_round(
        100.0 * 10.0 / 100.0 / 0.9,
        None,
        Some(0.01),
        odoo_tools::float_utils::RoundingMethod::HalfUp,
    )
    .unwrap();
    assert!(
        (details.taxes_data[0].tax_amount - expected).abs() < 1e-9,
        "{:?} vs {expected}",
        details.taxes_data[0].tax_amount
    );
    // ... and as a price-included tax: raw * amount / 100
    let details = super::tax_computation::get_tax_details(
        &division, 110.0, 1.0, 0.01, "round_per_line", &falsy, &falsy, &v!("total_included"), &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    assert!((details.taxes_data[0].tax_amount - 11.0).abs() < 1e-9);
}

#[tokio::test]
async fn test_get_tax_details_rounding_per_line_and_globally() {
    let (env, class) = fixture_env();
    let falsy = Value::Bool(false);
    let tax = cached_tax(&env, &class, 1, tax_values(1, "percent", 21.0)).await;
    // raw_base = 1.111 * 9 = 9.999 -> rounded per line to 10.0
    let details = super::tax_computation::get_tax_details(
        &tax, 1.111, 9.0, 0.01, "round_per_line", &falsy, &falsy, &falsy, &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    assert!((details.total_excluded - 10.0).abs() < 1e-9, "{:?}", details.total_excluded);
    assert!((details.taxes_data[0].tax_amount - 2.1).abs() < 1e-9);
    // round_globally keeps the raw values
    let details = super::tax_computation::get_tax_details(
        &tax, 1.111, 9.0, 0.01, "round_globally", &falsy, &falsy, &falsy, &falsy, &falsy, &falsy,
    )
    .await
    .unwrap();
    assert!((details.total_excluded - 9.999).abs() < 1e-9, "{:?}", details.total_excluded);
    assert!((details.taxes_data[0].tax_amount - 2.09979).abs() < 1e-9);
}

#[tokio::test]
async fn test_eval_tax_amount_registered_forms() {
    let (env, class) = fixture_env();
    let batch = Value::Bool(false);
    let context = vals! {"price_unit": 100.0, "quantity": 2.0, "raw_base": 100.0};
    // fixed: sign * quantity * amount
    let fixed = cached_tax(&env, &class, 1, tax_values(1, "fixed", 5.0)).await;
    let ret = fixed
        .call("_eval_tax_amount_fixed_amount", &[batch.clone(), v!(100.0), Value::Object(context.clone())], &Object::new())
        .await
        .unwrap();
    assert_eq!(call_value(ret), v!(10.0));
    // a percent tax is not a fixed tax: None
    let percent = cached_tax(&env, &class, 2, tax_values(1, "percent", 21.0)).await;
    let ret = percent
        .call("_eval_tax_amount_fixed_amount", &[batch.clone(), v!(100.0), Value::Object(context.clone())], &Object::new())
        .await
        .unwrap();
    assert!(call_value(ret).is_null());
    // price-excluded percent: raw_base * amount / 100
    let ret = percent
        .call(
            "_eval_tax_amount_price_excluded",
            &[batch.clone(), v!(100.0), Value::Object(context.clone())],
            &Object::new(),
        )
        .await
        .unwrap();
    assert!((call_value(ret).as_f64().unwrap() - 21.0).abs() < 1e-9);
    // price-included percent with a batch of two 21% taxes: the whole batch
    // percentage removes itself from the price
    let other = cached_tax(&env, &class, 3, tax_values(2, "percent", 21.0)).await;
    let batch_ids = super::rec_ids_value(&percent.model("account.tax").browse([
        percent.id().unwrap(),
        other.id().unwrap(),
    ]))
    .unwrap();
    let ret = percent
        .call("_eval_tax_amount_price_included", &[batch_ids, v!(121.0), Value::Object(context)], &Object::new())
        .await
        .unwrap();
    // total_percentage = 42/100: the two taxes of the batch remove themselves
    // from the price together
    let expected = 121.0 * (1.0 / 1.42) * 21.0 / 100.0;
    assert!((call_value(ret).as_f64().unwrap() - expected).abs() < 1e-9);
}

#[tokio::test]
async fn test_adapt_price_unit_to_another_taxes() {
    let (env, class) = fixture_env();
    // 21% price-included -> 6% price-included: 121 becomes 106
    let mut from_values = tax_values(1, "percent", 21.0);
    from_values.insert("price_include".to_string(), v!(true));
    let mut to_values = tax_values(2, "percent", 6.0);
    to_values.insert("price_include".to_string(), v!(true));
    let from = cached_tax(&env, &class, 1, from_values).await;
    let to = cached_tax(&env, &class, 2, to_values).await;
    let ret = from
        .model("account.tax")
        .call(
            "_adapt_price_unit_to_another_taxes",
            &[v!(121.0), Value::Bool(false), super::rec_ids_value(&from).unwrap(), super::rec_ids_value(&to).unwrap()],
            &Object::new(),
        )
        .await
        .unwrap();
    assert!((call_value(ret).as_f64().unwrap() - 106.0).abs() < 1e-9);
    // an original tax that is price-excluded: the price unit is kept as is
    let excluded = cached_tax(&env, &class, 3, tax_values(1, "percent", 21.0)).await;
    let ret = excluded
        .model("account.tax")
        .call(
            "_adapt_price_unit_to_another_taxes",
            &[v!(100.0), Value::Bool(false), super::rec_ids_value(&excluded).unwrap(), super::rec_ids_value(&to).unwrap()],
            &Object::new(),
        )
        .await
        .unwrap();
    assert_eq!(call_value(ret), v!(100.0));
    // same taxes on both sides: kept as is
    let ret = from
        .model("account.tax")
        .call(
            "_adapt_price_unit_to_another_taxes",
            &[v!(121.0), Value::Bool(false), super::rec_ids_value(&from).unwrap(), super::rec_ids_value(&from).unwrap()],
            &Object::new(),
        )
        .await
        .unwrap();
    assert_eq!(call_value(ret), v!(121.0));
}

// ---------------------------------------------------------------------------
// The base line helpers
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_export_base_line_extra_tax_data() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let base_line = vals! {
        "computation_key": "key-1",
        "manual_total_excluded_currency": Value::Null,
        "manual_total_excluded": 100.0,
        "manual_tax_amounts": v!({"1": v!({"tax_amount": 21.0})}),
        "currency_id": 1,
        "price_unit": 121.0,
        "discount": 0.0,
        "quantity": 1.0,
        "rate": 1.0,
    };
    let ret = recs.call("_export_base_line_extra_tax_data", &[Value::Object(base_line)], &Object::new()).await.unwrap();
    let exported = call_value(ret);
    assert_eq!(exported.get("computation_key").and_then(Value::as_str), Some("key-1"));
    // the None manual_total_excluded_currency is not exported
    assert!(exported.get("manual_total_excluded_currency").is_none());
    assert_eq!(exported.get("manual_total_excluded").and_then(Value::as_f64), Some(100.0));
    // the source data is stored with it
    assert_eq!(exported.get("currency_id").and_then(Value::as_i64), Some(1));
    assert_eq!(exported.get("price_unit").and_then(Value::as_f64), Some(121.0));
    // without manual amounts nothing is stored
    let ret = recs
        .call(
            "_export_base_line_extra_tax_data",
            &[Value::Object(vals! {
                "computation_key": "k",
                "manual_total_excluded_currency": Value::Null,
                "manual_total_excluded": Value::Null,
                "manual_tax_amounts": v!({}),
            })],
            &Object::new(),
        )
        .await
        .unwrap();
    let exported = call_value(ret);
    assert_eq!(exported.get("computation_key").and_then(Value::as_str), Some("k"));
    assert!(exported.get("price_unit").is_none());
}

#[tokio::test]
async fn test_reverse_quantity_base_line_extra_tax_data() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let ret = recs
        .call(
            "_reverse_quantity_base_line_extra_tax_data",
            &[Value::Object(vals! {
                "quantity": 2.0,
                "manual_total_excluded": 100.0,
                "manual_tax_amounts": v!({"7": v!({"tax_amount": 21.0, "base_amount": 100.0})}),
            })],
            &Object::new(),
        )
        .await
        .unwrap();
    let reversed = call_value(ret);
    assert_eq!(reversed.get("quantity").and_then(Value::as_f64), Some(-2.0));
    assert_eq!(reversed.get("manual_total_excluded").and_then(Value::as_f64), Some(-100.0));
    let amounts = reversed.get("manual_tax_amounts").and_then(Value::as_object).unwrap();
    assert_eq!(amounts.get("7").unwrap().get("tax_amount").and_then(Value::as_f64), Some(-21.0));
    assert_eq!(amounts.get("7").unwrap().get("base_amount").and_then(Value::as_f64), Some(-100.0));
    // falsy input stays None
    let ret = recs
        .call("_reverse_quantity_base_line_extra_tax_data", &[Value::Bool(false)], &Object::new())
        .await
        .unwrap();
    assert!(call_value(ret).is_null());
}

#[tokio::test]
async fn test_turn_base_line_is_refund_flag_off() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let base_line = vals! {
        "is_refund": true,
        "quantity": 2.0,
        "tax_details": vals! {
            "raw_total_excluded": -100.0,
            "raw_total_included": -121.0,
            "raw_total_excluded_currency": -100.0,
            "raw_total_included_currency": -121.0,
            "total_excluded": -100.0,
            "total_included": -121.0,
            "total_excluded_currency": -100.0,
            "total_included_currency": -121.0,
            "delta_total_excluded": 1.0,
            "delta_total_excluded_currency": 1.0,
            "taxes_data": v!([
                v!({"raw_base_amount": -100.0, "raw_tax_amount": -21.0,
                    "base_amount": -100.0, "tax_amount": -21.0,
                    "raw_base_amount_currency": -100.0, "raw_tax_amount_currency": -21.0,
                    "base_amount_currency": -100.0, "tax_amount_currency": -21.0}),
            ]),
        },
    };
    let ret = recs.call("_turn_base_line_is_refund_flag_off", &[Value::Object(base_line)], &Object::new()).await.unwrap();
    let turned = call_value(ret);
    assert_eq!(turned.get("is_refund"), Some(&Value::Bool(false)));
    assert_eq!(turned.get("quantity").and_then(Value::as_f64), Some(-2.0));
    let details = turned.get("tax_details").and_then(Value::as_object).unwrap();
    assert_eq!(details.get("raw_total_excluded").and_then(Value::as_f64), Some(100.0));
    assert_eq!(details.get("total_included_currency").and_then(Value::as_f64), Some(121.0));
    assert_eq!(details.get("delta_total_excluded").and_then(Value::as_f64), Some(-1.0));
    let taxes_data = details.get("taxes_data").and_then(Value::as_slice).unwrap();
    assert_eq!(taxes_data[0].get("base_amount").and_then(Value::as_f64), Some(100.0));
    assert_eq!(taxes_data[0].get("raw_tax_amount_currency").and_then(Value::as_f64), Some(21.0));
    // a non-refund line is returned unchanged
    let plain = vals! {"is_refund": false, "quantity": 2.0};
    let ret = recs.call("_turn_base_line_is_refund_flag_off", &[Value::Object(plain)], &Object::new()).await.unwrap();
    assert_eq!(call_value(ret).get("quantity").and_then(Value::as_f64), Some(2.0));
}

#[tokio::test]
async fn test_import_base_line_extra_tax_data() {
    let (env, class) = fixture_env();
    // two cached taxes, exactly the ones the manual amounts are keyed by
    let tax1 = cached_tax(&env, &class, 7, tax_values(1, "percent", 21.0)).await;
    let tax2 = cached_tax(&env, &class, 8, tax_values(2, "percent", 6.0)).await;
    let taxes = tax1.model("account.tax").browse([tax1.id().unwrap(), tax2.id().unwrap()]);
    let base_line = vals! {
        "tax_ids": super::rec_ids_value(&taxes).unwrap(),
        "currency_id": 1,
        "price_unit": 121.0,
        "discount": 0.0,
        "quantity": 1.0,
        "rate": 1.0,
    };
    let extra_tax_data = vals! {
        "computation_key": "key-1",
        "currency_id": 1,
        "price_unit": 121.0,
        "discount": 0.0,
        "quantity": 1.0,
        "rate": 1.0,
        "manual_total_excluded": 100.0,
        "manual_tax_amounts": v!({
            "7": v!({"tax_amount": 21.0, "base_amount": 100.0}),
            "8": v!({"tax_amount": 6.0, "base_amount": 100.0}),
        }),
    };
    let ret = tax1
        .model("account.tax")
        .call(
            "_import_base_line_extra_tax_data",
            &[Value::Object(base_line), Value::Object(extra_tax_data)],
            &Object::new(),
        )
        .await
        .unwrap();
    let imported = call_value(ret);
    assert_eq!(imported.get("computation_key").and_then(Value::as_str), Some("key-1"));
    assert_eq!(imported.get("price_unit").and_then(Value::as_f64), Some(121.0));
    assert_eq!(imported.get("manual_total_excluded").and_then(Value::as_f64), Some(100.0));
    let amounts = imported.get("manual_tax_amounts").and_then(Value::as_object).unwrap();
    assert_eq!(amounts.get("7").unwrap().get("tax_amount").and_then(Value::as_f64), Some(21.0));
    // a different price_unit: only the computation key is kept
    let base_line = vals! {
        "tax_ids": super::rec_ids_value(&taxes).unwrap(),
        "currency_id": 1,
        "price_unit": 999.0,
        "discount": 0.0,
        "quantity": 1.0,
        "rate": 1.0,
    };
    let extra_tax_data = vals! {
        "computation_key": "key-1",
        "currency_id": 1,
        "price_unit": 121.0,
    };
    let ret = tax1
        .model("account.tax")
        .call(
            "_import_base_line_extra_tax_data",
            &[Value::Object(base_line), Value::Object(extra_tax_data)],
            &Object::new(),
        )
        .await
        .unwrap();
    let imported = call_value(ret);
    assert_eq!(imported.get("computation_key").and_then(Value::as_str), Some("key-1"));
    assert!(imported.get("price_unit").is_none());
}

// ---------------------------------------------------------------------------
// The field helpers, on the fixture registry
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_price_include() {
    let (env, class) = fixture_env();
    // the override wins
    let tax = cached_tax(&env, &class, 1, {
        let mut values = tax_values(1, "percent", 21.0);
        values.insert("price_include_override".to_string(), v!("tax_included"));
        values
    })
    .await;
    tax.call("_compute_price_include", &[], &Object::new()).await.unwrap();
    assert_eq!(tax.get("price_include").await.unwrap(), Value::Bool(true));
    // the company default applies without an override
    let tax = cached_tax(&env, &class, 2, {
        let mut values = tax_values(1, "percent", 21.0);
        values.insert("company_price_include".to_string(), v!("tax_included"));
        values
    })
    .await;
    tax.call("_compute_price_include", &[], &Object::new()).await.unwrap();
    assert_eq!(tax.get("price_include").await.unwrap(), Value::Bool(true));
    // an override of 'tax_excluded' beats the company default
    let tax = cached_tax(&env, &class, 3, {
        let mut values = tax_values(1, "percent", 21.0);
        values.insert("company_price_include".to_string(), v!("tax_included"));
        values.insert("price_include_override".to_string(), v!("tax_excluded"));
        values
    })
    .await;
    tax.call("_compute_price_include", &[], &Object::new()).await.unwrap();
    assert_eq!(tax.get("price_include").await.unwrap(), Value::Bool(false));
}

#[tokio::test]
async fn test_search_price_include_registered() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    let ret = recs.call("_search_price_include", &[v!("in"), v!([true])], &Object::new()).await.unwrap();
    assert_eq!(
        call_value(ret),
        v!([
            "|",
            v!(["price_include_override", "=", "tax_included"]),
            "&",
            v!(["price_include_override", "=", false]),
            v!(["company_price_include", "=", "tax_included"]),
        ])
    );
    let ret = recs.call("_search_price_include", &[v!("not in"), v!([true])], &Object::new()).await.unwrap();
    assert_eq!(
        call_value(ret),
        v!([
            "|",
            v!(["price_include_override", "=", "tax_excluded"]),
            "&",
            v!(["price_include_override", "=", false]),
            v!(["company_price_include", "=", "tax_excluded"]),
        ])
    );
    // other operators: NotImplementedError in Python
    let err = recs.call("_search_price_include", &[v!("like"), v!(["x"])], &Object::new()).await;
    assert!(err.is_err());
    // assert list(value) == [True]
    let err = recs.call("_search_price_include", &[v!("in"), v!([true, false])], &Object::new()).await;
    assert!(err.is_err());
}

#[tokio::test]
async fn test_constrains_name_without_duplicates() {
    let (env, class) = fixture_env();
    // the duplicate search on the null cursor finds nothing: no error; the
    // company and country the constraint reads are cached (the null cursor
    // cannot fetch them, and reading a field of a missing record raises
    // MissingError like in Python)
    let company = env.model("res.company").browse([odoo_orm::identifiers::Id::Db(1)]);
    company
        .update_cache(vals! {"name": "test company", "root_id": Value::Bool(false)}, false)
        .await
        .unwrap();
    let tax = cached_tax(&env, &class, 1, {
        let mut values = tax_values(1, "percent", 21.0);
        values.insert("name".to_string(), v!("VAT 21%"));
        values.insert("type_tax_use".to_string(), v!("sale"));
        values.insert("tax_scope".to_string(), Value::Bool(false));
        values.insert("company_id".to_string(), v!(1));
        values.insert("country_id".to_string(), Value::Bool(false));
        values
    })
    .await;
    tax.call("_constrains_name", &[], &Object::new()).await.unwrap();
}

#[tokio::test]
async fn test_sanitize_vals() {
    let (env, class) = fixture_env();
    let recs = Records::new(env, class, ());
    // plain descriptions are wrapped in a <div>
    let ret = recs
        .call("_sanitize_vals", &[Value::Object(vals! {"description": "Simple text"})], &Object::new())
        .await
        .unwrap();
    let sanitized = call_value(ret);
    assert_eq!(sanitized.get("description").and_then(Value::as_str), Some("<div>Simple text</div>"));
    // descriptions with markup are kept
    let ret = recs
        .call("_sanitize_vals", &[Value::Object(vals! {"description": "<p>Kept</p>"})], &Object::new())
        .await
        .unwrap();
    let sanitized = call_value(ret);
    assert_eq!(sanitized.get("description").and_then(Value::as_str), Some("<p>Kept</p>"));
    // invoice/refund repartition commands are dispatched into repartition_line_ids
    let ret = recs
        .call(
            "_sanitize_vals",
            &[Value::Object(vals! {
                "invoice_repartition_line_ids": v!([v!([0, 0, v!({"repartition_type": "base"})])]),
                "refund_repartition_line_ids": v!([v!([0, 0, v!({"repartition_type": "tax"})])]),
            })],
            &Object::new(),
        )
        .await
        .unwrap();
    let sanitized = call_value(ret);
    let repartition = sanitized.get("repartition_line_ids").and_then(Value::as_slice).unwrap();
    assert_eq!(repartition.len(), 2);
    assert_eq!(
        repartition[0].idx(2).and_then(|values| values.get("document_type")).and_then(Value::as_str),
        Some("invoice")
    );
    assert_eq!(
        repartition[1].idx(2).and_then(|values| values.get("document_type")).and_then(Value::as_str),
        Some("refund")
    );
    assert_eq!(sanitized.get("invoice_repartition_line_ids").and_then(Value::as_slice).unwrap().len(), 0);
    assert_eq!(sanitized.get("refund_repartition_line_ids").and_then(Value::as_slice).unwrap().len(), 0);
    // an update command keeps its id and gets the document type
    let ret = recs
        .call(
            "_sanitize_vals",
            &[Value::Object(vals! {
                "refund_repartition_line_ids": v!([v!([1, 42, v!({"factor_percent": 100.0})])]),
            })],
            &Object::new(),
        )
        .await
        .unwrap();
    let sanitized = call_value(ret);
    let repartition = sanitized.get("repartition_line_ids").and_then(Value::as_slice).unwrap();
    assert_eq!(repartition[0].as_slice().map(<[Value]>::to_vec).unwrap()[..2], vec![v!(1), v!(42)]);
    assert_eq!(
        repartition[0].idx(2).and_then(|values| values.get("document_type")).and_then(Value::as_str),
        Some("refund")
    );
    // both repartition_line_ids and a dispatch: repartition_line_ids is dropped
    let ret = recs
        .call(
            "_sanitize_vals",
            &[Value::Object(vals! {
                "repartition_line_ids": v!([v!([4, 9])]),
                "invoice_repartition_line_ids": v!([v!([0, 0, v!({})])]),
            })],
            &Object::new(),
        )
        .await
        .unwrap();
    let sanitized = call_value(ret);
    let repartition = sanitized.get("repartition_line_ids").and_then(Value::as_slice).unwrap();
    assert_eq!(repartition.len(), 1);
    assert_eq!(repartition[0].as_slice().map(<[Value]>::to_vec).unwrap()[..2], vec![v!(0), v!(0)]);
}
