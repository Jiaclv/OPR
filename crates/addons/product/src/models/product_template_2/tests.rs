//! Tests of unit product-mdl-product_template_2: the registration tables of
//! the `product.template` extension, the pure-return methods, the document
//! domain and the combination enumerations (`product_template.py:1481-1900`,
//! the parts that need no database — the fixture runs over a null cursor
//! whose queries succeed and return no rows, and seeds the caches of the
//! browsed records).

use std::collections::HashMap;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, MethodCtx, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

use super::defs;
use super::shared::ids_of_value;
use super::ProductTemplateMethods;

// ---------------------------------------------------------------------------
// Test stubs of the cross-model methods the bodies call dynamically
// (`recs.call(...)`): canned answers driven by the environment context, so
// that the control flow of the ported bodies runs without a database.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// Test stub of `_get_own_attribute_exclusions`: the exclusions of the
    /// test come from the `test_exclusions` context key (`{ptav_id: [ids]}`).
    /// Like the Python method, the stub returns an entry for *every* active
    /// ptav of the template (the `test_ptav_ids` context key, default 1-4),
    /// with an empty list when the ptav excludes nothing.
    async fn stub_exclusions(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let exclusions = recs.env().context().get("test_exclusions").cloned().unwrap_or_else(|| v!({}));
        let ptav_ids: Vec<i64> = recs
            .env()
            .context()
            .get("test_ptav_ids")
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_else(|| vec![1, 2, 3, 4]);
        let mut result = Object::new();
        for ptav_id in ptav_ids {
            let key = ptav_id.to_string();
            let excluded = exclusions.get(&key).cloned().unwrap_or_else(|| v!([]));
            result.insert(key, excluded);
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// Test stub of `_is_combination_possible`: `false` when any ptav of the
    /// combination is listed in the `test_impossible` context key.
    async fn stub_combination_possible(recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let combination = args.first().cloned().unwrap_or(Value::Null);
        let impossible: Vec<i64> = recs
            .env()
            .context()
            .get("test_impossible")
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let rejected = ids_of_value(&combination)
            .iter()
            .any(|id| id.as_i64().is_some_and(|int_id| impossible.contains(&int_id)));
        Ok(Ret::Value(Value::from(!rejected)))
    }
}

odoo_orm::method! {
    /// Test stub of `has_dynamic_attributes`: the `test_dynamic` context key
    /// (default `true`).
    async fn stub_dynamic(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(
            recs.env().context().get("test_dynamic").cloned().unwrap_or_else(|| v!(true)),
        ))
    }
}

odoo_orm::method! {
    /// Test stub of `_get_variant_for_combination`: browses the ids of the
    /// `test_variant_ids` context key when set, the empty recordset otherwise.
    async fn stub_variant(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ids = recs.env().context().get("test_variant_ids").cloned().unwrap_or(Value::Null);
        Ok(Ret::Records(recs.model("product.product").browse(ids_of_value(&ids))))
    }
}

odoo_orm::method! {
    /// Test stub of `_ids2str` (product_template_attribute_value.py:175):
    /// `','.join([str(i) for i in sorted(self.ids)])`.
    async fn stub_ids2str(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut ids = recs.int_ids()?;
        ids.sort();
        Ok(Ret::Value(Value::from(
            ids.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(","),
        )))
    }
}

odoo_orm::method! {
    /// Test stub of `_only_active` (product_template_attribute_value.py:169):
    /// the values whose `ptav_active` is truthy (seeded in the test caches).
    async fn stub_only_active(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let active = recs
            .filtered(|ptav| Box::pin(async move { Ok(ptav.get("ptav_active").await?.is_truthy()) }))
            .await?;
        Ok(Ret::Records(active))
    }
}

odoo_orm::method! {
    /// Test stub of `_without_no_variant_attributes`: the test values have no
    /// no_variant attribute, so the recordset is returned unchanged.
    async fn stub_without_no_variant(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Records(recs.clone()))
    }
}

odoo_orm::method! {
    /// Test stub of `res.groups._is_feature_enabled`: the `test_uom_group`
    /// context key (default `false`: the multi-uom feature is disabled).
    async fn stub_feature_enabled(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(
            recs.env().context().get("test_uom_group").cloned().unwrap_or_else(|| v!(false)),
        ))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.model.data._update_xmlids`: a no-op.
    async fn stub_update_xmlids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// Test stub of `ir.model.data._xmlid_to_res_model_res_id`: no xmlid is
    /// known to the fixture, so the `(None, None)` of the not-found branch.
    async fn stub_xmlid_to_res_model_res_id(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(["", 0])))
    }
}

// ---------------------------------------------------------------------------
// The fixture: a registry over a null cursor, with the comodels the bodies
// touch and the caches of the browsed records seeded by the tests.
// ---------------------------------------------------------------------------

/// A `ModelClass` with the given fields and method chains (the unit methods,
/// then the stubs, then the BaseModel implementations so that a `super()`
/// through the chain reaches them).
fn class(name: &str, meta: ModelMeta, fields: Vec<FieldDef>, methods: Vec<Method>) -> ModelClass {
    let mut class = ModelClass::new(name, meta);
    let mut all_fields = fields;
    let mut id_field = FieldDef::id();
    id_field.setup_attrs(name, "id");
    all_fields.push(id_field);
    for mut field in all_fields {
        let field_name = field.name.clone();
        field.setup_attrs(name, &field_name);
        class.fields.insert(field_name, field);
    }
    let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
    for method in methods {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for method in odoo_orm::models::base_model_methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for (name, methods) in chains {
        class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
    }
    class
}

/// The fixture registry: `product.template` (this unit's methods and the
/// stubs), `product.template.attribute.value` (ids 1-4 on the attribute lines
/// 10-11), `product.template.attribute.line`, `product.attribute`,
/// `product.product`, `uom.uom`, `res.groups`, `product.pricelist` and
/// `ir.model.data`.
fn test_registry() -> Arc<Registry> {
    let mut registry = Registry::init("product_template_2_tests", Vec::new());

    let mut methods = ProductTemplateMethods.methods();
    methods.push(Method::new("_get_own_attribute_exclusions", stub_exclusions));
    methods.push(Method::new("_is_combination_possible", stub_combination_possible));
    methods.push(Method::new("has_dynamic_attributes", stub_dynamic));
    methods.push(Method::new("_get_variant_for_combination", stub_variant));
    registry.set_model(
        "product.template",
        Arc::new(class(
            "product.template",
            ProductTemplateMethods.meta(),
            vec![
                FieldDef::boolean("active"),
                FieldDef::char("type"),
                FieldDef::integer("product_variant_count"),
                FieldDef::boolean("has_configurable_attributes"),
                FieldDef::many2many(
                    "valid_product_template_attribute_line_ids",
                    "product.template.attribute.line",
                    "product_template_valid_attribute_line_rel",
                    "product_template_id",
                    "product_template_attribute_line_id",
                ),
                FieldDef::many2one("uom_id", "uom.uom"),
                FieldDef::many2many("uom_ids", "uom.uom", "", "", ""),
                FieldDef::many2one("product_variant_id", "product.product"),
                FieldDef::one2many("product_variant_ids", "product.product", "product_tmpl_id"),
            ],
            methods,
        )),
    );
    registry.set_model(
        "product.template.attribute.value",
        Arc::new(class(
            "product.template.attribute.value",
            ModelMeta::new("product.template.attribute.value"),
            vec![
                FieldDef::boolean("ptav_active"),
                FieldDef::many2one("attribute_line_id", "product.template.attribute.line"),
            ],
            vec![
                Method::new("_ids2str", stub_ids2str),
                Method::new("_only_active", stub_only_active),
                Method::new("_without_no_variant_attributes", stub_without_no_variant),
            ],
        )),
    );
    registry.set_model(
        "product.template.attribute.line",
        Arc::new(class(
            "product.template.attribute.line",
            ModelMeta::new("product.template.attribute.line"),
            vec![
                FieldDef::one2many("product_template_value_ids", "product.template.attribute.value", "attribute_line_id"),
                FieldDef::many2one("attribute_id", "product.attribute"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "product.attribute",
        Arc::new(class(
            "product.attribute",
            ModelMeta::new("product.attribute"),
            vec![FieldDef::selection(
                "display_type",
                odoo_orm::fields::SelectionSpec::Static(vec![("color".into(), "Color".into())]),
            )],
            Vec::new(),
        )),
    );
    registry.set_model(
        "product.product",
        Arc::new(class(
            "product.product",
            ModelMeta::new("product.product"),
            vec![
                FieldDef::boolean("active"),
                FieldDef::char("display_name"),
                // the o2m navigation of product_variant_ids searches on it
                FieldDef::many2one("product_tmpl_id", "product.template"),
                // the variant lookup domain of `_get_variant_id_for_combination`
                FieldDef::char("combination_indices"),
                // the log-access columns a `_log_access = True` model stamps
                FieldDef::many2one("create_uid", "res.users"),
                FieldDef::datetime("create_date"),
                FieldDef::many2one("write_uid", "res.users"),
                FieldDef::datetime("write_date"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model("uom.uom", Arc::new(class("uom.uom", ModelMeta::new("uom.uom"), Vec::new(), Vec::new())));
    registry.set_model(
        "res.groups",
        Arc::new(class(
            "res.groups",
            ModelMeta::new("res.groups"),
            Vec::new(),
            vec![Method::new("_is_feature_enabled", stub_feature_enabled)],
        )),
    );
    registry.set_model(
        "product.pricelist",
        Arc::new(class("product.pricelist", ModelMeta::new("product.pricelist"), Vec::new(), Vec::new())),
    );
    registry.set_model(
        "res.users",
        Arc::new(class("res.users", ModelMeta::new("res.users"), Vec::new(), Vec::new())),
    );
    registry.set_model(
        "ir.model.data",
        Arc::new(class(
            "ir.model.data",
            ModelMeta::new("ir.model.data"),
            Vec::new(),
            vec![
                Method::new("_update_xmlids", stub_update_xmlids),
                Method::new("_xmlid_to_res_model_res_id", stub_xmlid_to_res_model_res_id),
            ],
        )),
    );
    Arc::new(registry)
}

/// A `product.template` recordset of the fixture.
fn test_recs() -> Records {
    odoo_orm::environments::Environment::null_cursor(test_registry()).model("product.template")
}

/// Seed the cache of a recordset (`update_cache(values, validate=False)`).
async fn seed(recs: &Records, values: Object) {
    recs.update_cache(values, false).await.expect("seed the cache");
}

/// The ptav ids 1/2 sit on attribute line 10 and 3/4 on line 11; the lines
/// belong to the 'color' attribute 20; the template 1 carries both lines.
async fn seed_attribute_fixture(recs: &Records) -> Records {
    let template = recs.browse([1]);
    seed(
        &template,
        vals! {
            "active": true,
            "valid_product_template_attribute_line_ids": v!([10, 11]),
        }
        .into(),
    )
    .await;
    let ptals = recs.env().model("product.template.attribute.line");
    seed(&ptals.browse([10]), vals! {"attribute_id": 20, "product_template_value_ids": v!([1, 2])}.into()).await;
    seed(&ptals.browse([11]), vals! {"attribute_id": 20, "product_template_value_ids": v!([3, 4])}.into()).await;
    let ptavs = recs.env().model("product.template.attribute.value");
    for ptav_id in 1..=4 {
        seed(
            &ptavs.browse([ptav_id]),
            vals! {
                "ptav_active": true,
                "attribute_line_id": if ptav_id <= 2 { 10 } else { 11 },
            }
            .into(),
        )
        .await;
    }
    let attributes = recs.env().model("product.attribute");
    seed(&attributes.browse([20]), vals! {"display_type": "color"}.into()).await;
    template
}

/// Invoke a method through the class chain (like `recs.call`, but on a
/// possibly multi/empty recordset and without the flag wrappers).
async fn call_on_class(recs: &Records, name: &str, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
    let class = recs.env().registry().get_model(recs.model_name())?;
    let chain = class
        .method_chain(name)
        .ok_or_else(|| OdooError::internal(format!("method {name} not registered")))?;
    let func = chain.get(0).expect("non-empty chain").func;
    let mut cx = MethodCtx::new(Arc::clone(chain), 0);
    func(recs, args, kwargs, &mut cx).await
}

/// The ids of a `Ret::Records` result.
fn ids_of(ret: &Ret) -> Vec<i64> {
    match ret {
        Ret::Records(recs) => recs.int_ids().expect("db ids"),
        other => panic!("expected a recordset, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// The registration tables
// ---------------------------------------------------------------------------

#[test]
fn test_meta_describes_the_python_extension() {
    let meta = ProductTemplateMethods.meta();
    assert_eq!(ProductTemplateMethods.module(), "product");
    // `_inherit = 'product.template'`, no `_name`: a pure extension
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["product.template".to_string()]);
    // the extension declares no field (they belong to the defining unit)
    assert!(ProductTemplateMethods.fields().is_empty());
}

#[test]
fn test_methods_registered_in_python_order() {
    let names: Vec<&str> = ProductTemplateMethods.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_create_product_variant",                  // product_template.py:1481
            "_create_first_product_variant",            // :1528
            "_get_variant_id_for_combination",          // :1541
            "_get_first_possible_variant_id",           // :1559
            "_get_first_possible_combination",          // :1565
            "_get_first_available_combination",         // :1578
            "_cartesian_product",                       // :1592
            "_get_possible_combinations",               // :1694
            "_get_closest_possible_combination",        // :1739
            "_get_closest_possible_combinations",       // :1752
            "_get_placeholder_filename",                // :1785
            "_get_product_placeholder_filename",        // :1791
            "get_single_product_variant",               // :1794
            "get_empty_list_help",                      // :1812
            "get_import_templates",                     // :1819
            "get_contextual_price",                     // :1825
            "_get_contextual_price",                    // :1828
            "_get_contextual_pricelist",                // :1836
            "_get_product_document_domain",             // :1843
            "_get_list_price",                          // :1848
            "_service_tracking_blacklist",              // :1855
            "_has_multiple_uoms",                       // :1862
            "_get_available_uoms",                      // :1867
            "_get_main_uom",                            // :1876
            "_demo_configure_variants",                 // :1889
        ]
    );
}

#[test]
fn test_decorator_flags() {
    let methods = ProductTemplateMethods.methods();
    let flags_of = |name: &str| {
        methods
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.flags.clone())
            .unwrap_or_else(|| panic!("method {name} not registered"))
    };
    // @api.ormcache('self.id', 'frozenset(filtered_combination.ids)')
    let variant_id_cache = flags_of("_get_variant_id_for_combination").ormcache.expect("ormcache");
    assert_eq!(variant_id_cache.cache_name, "default");
    assert_eq!(
        variant_id_cache.keys,
        vec![
            "self.id".to_string(),
            "frozenset(filtered_combination.ids)".to_string()
        ]
    );
    // @api.ormcache('self.id')
    let first_variant_cache = flags_of("_get_first_possible_variant_id").ormcache.expect("ormcache");
    assert_eq!(first_variant_cache.keys, vec!["self.id".to_string()]);
    // @api.model
    for name in ["get_empty_list_help", "get_import_templates", "_service_tracking_blacklist", "_demo_configure_variants"] {
        assert!(flags_of(name).model, "{name} is a model method");
    }
}

#[test]
fn test_defs_lists_the_extension() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    // the pure extension has no `_name`
    assert_eq!(defs[0].meta().name, None);
    assert_eq!(defs[0].meta().inherit, vec!["product.template".to_string()]);
}

// ---------------------------------------------------------------------------
// The simple returns and domains
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_list_price_returns_the_price() {
    let recs = test_recs().browse([1]);
    let ret = call_on_class(&recs, "_get_list_price", &[v!(42.5)], &Object::new()).await.unwrap();
    match ret {
        Ret::Value(value) => assert_eq!(value.to_f64(), Some(42.5)),
        other => panic!("_get_list_price returned {other:?}"),
    }
}

#[tokio::test]
async fn test_get_import_templates_shape() {
    let recs = test_recs();
    let ret = call_on_class(&recs, "get_import_templates", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    let items = value.as_slice().expect("a list");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].get("label").and_then(Value::as_str), Some("Template for Products"));
    assert_eq!(
        items[0].get("template").and_then(Value::as_str),
        Some("/product/static/xls/products_import_template.xlsx")
    );
}

#[tokio::test]
async fn test_service_tracking_blacklist_is_empty() {
    let recs = test_recs();
    let ret = call_on_class(&recs, "_service_tracking_blacklist", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert!(value.as_slice().expect("a list").is_empty());
}

#[tokio::test]
async fn test_get_product_placeholder_filename_constant() {
    let recs = test_recs().browse([1]);
    let ret = call_on_class(&recs, "_get_product_placeholder_filename", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_str(), Some("product/static/img/placeholder_thumbnail.png"));
}

#[tokio::test]
async fn test_get_placeholder_filename_branches() {
    let recs = test_recs().browse([1]);
    // an image field gives the product placeholder
    let ret = call_on_class(&recs, "_get_placeholder_filename", &[v!("image_1024")], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_str(), Some("product/static/img/placeholder_thumbnail.png"));
    // any other field falls back on the BaseModel implementation (False)
    let ret = call_on_class(&recs, "_get_placeholder_filename", &[v!("description")], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert!(!value.is_truthy(), "the base implementation answers False");
}

#[tokio::test]
async fn test_get_product_document_domain() {
    let recs = test_recs().browse([1]);
    let ret = call_on_class(&recs, "_get_product_document_domain", &[], &Object::new()).await.unwrap();
    let Ret::Value(domain) = ret else { panic!("expected a domain") };
    // `(res_model = product.template & res_id in [1]) | (res_model = product.product
    //  & res_id in [])` — the variants read over the null cursor come back empty
    let leaf = |field: &str, operator: &str, value: Value| {
        Value::from_vec(vec![Value::from(field), Value::from(operator), value])
    };
    let expected = Value::from_vec(vec![
        Value::from("|"),
        Value::from("&"),
        leaf("res_model", "=", Value::from("product.template")),
        leaf("res_id", "in", v!([1])),
        Value::from("&"),
        leaf("res_model", "=", Value::from("product.product")),
        leaf("res_id", "in", v!([])),
    ]);
    assert_eq!(domain.py_repr(), expected.py_repr());
    odoo_orm::domains::Domain::new_internal(&domain).expect("the domain parses back");
}

#[tokio::test]
async fn test_get_contextual_pricelist_reads_the_context() {
    let recs = test_recs().browse([1]);
    // no `pricelist` key: the empty recordset
    let ret = call_on_class(&recs, "_get_contextual_pricelist", &[], &Object::new()).await.unwrap();
    assert!(ids_of(&ret).is_empty());
    // a `pricelist` id in the context: browsed on product.pricelist
    let contextual = recs.with_context(vals! {"pricelist": 3});
    let ret = call_on_class(&contextual, "_get_contextual_pricelist", &[], &Object::new()).await.unwrap();
    assert_eq!(ids_of(&ret), vec![3]);
}

#[tokio::test]
async fn test_get_single_product_variant() {
    let recs = test_recs().browse([1]);
    // one variant, no configurable attributes: the configurator stays closed
    seed(
        &recs,
        vals! {
            "product_variant_count": 1,
            "has_configurable_attributes": false,
            "product_variant_id": 9,
        }
        .into(),
    )
    .await;
    let variant = recs.recs("product_variant_id").await.expect("the m2o navigates");
    seed(&variant, vals! {"display_name": "Desk"}.into()).await;
    let ret = call_on_class(&recs, "get_single_product_variant", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    assert_eq!(value.get("product_id").and_then(Value::as_i64), Some(9));
    assert_eq!(value.get("product_name").and_then(Value::as_str), Some("Desk"));

    // a configurable product: the empty dict
    seed(&recs, vals! {"has_configurable_attributes": true}.into()).await;
    let ret = call_on_class(&recs, "get_single_product_variant", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    assert!(value.as_object().expect("a dict").is_empty());

    // several variants: the empty dict
    seed(&recs, vals! {"product_variant_count": 3, "has_configurable_attributes": false}.into()).await;
    let ret = call_on_class(&recs, "get_single_product_variant", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    assert!(value.as_object().expect("a dict").is_empty());
}

// ---------------------------------------------------------------------------
// The uom helpers
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_available_uoms() {
    let recs = test_recs();
    // the empty recordset gives the empty uom.uom recordset
    let ret = call_on_class(&recs, "_get_available_uoms", &[], &Object::new()).await.unwrap();
    assert!(ids_of(&ret).is_empty());

    let template = recs.browse([1]);
    seed(&template, vals! {"uom_id": 5, "uom_ids": v!([6, 7])}.into()).await;
    // the multi-uom feature disabled: only the main uom
    let ret = call_on_class(&template, "_get_available_uoms", &[], &Object::new()).await.unwrap();
    assert_eq!(ids_of(&ret), vec![5]);
    // the feature enabled: the main uom and the packaging uoms
    let enabled = template.with_context(vals! {"test_uom_group": true});
    let ret = call_on_class(&enabled, "_get_available_uoms", &[], &Object::new()).await.unwrap();
    assert_eq!(ids_of(&ret), vec![5, 6, 7]);
}

#[tokio::test]
async fn test_has_multiple_uoms() {
    let recs = test_recs().browse([1]);
    seed(&recs, vals! {"type": "consu", "uom_id": 5, "uom_ids": v!([6, 7])}.into()).await;
    // one uom: false
    let ret = call_on_class(&recs, "_has_multiple_uoms", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a bool") };
    assert!(!value.is_truthy());
    // several uoms: true
    let enabled = recs.with_context(vals! {"test_uom_group": true});
    let ret = call_on_class(&enabled, "_has_multiple_uoms", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a bool") };
    assert!(value.is_truthy());
    // a combo product: false whatever the uoms
    seed(&recs, vals! {"type": "combo"}.into()).await;
    let ret = call_on_class(&enabled, "_has_multiple_uoms", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a bool") };
    assert!(!value.is_truthy());
}

#[tokio::test]
async fn test_get_main_uom() {
    let recs = test_recs().browse([1]);
    seed(&recs, vals! {"uom_id": 5}.into()).await;
    let ret = call_on_class(&recs, "_get_main_uom", &[], &Object::new()).await.unwrap();
    assert_eq!(ids_of(&ret), vec![5]);
}

// ---------------------------------------------------------------------------
// The combination machinery
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_cartesian_product_prunes_exclusions() {
    let recs = test_recs().browse([1]);
    // Python: all_exclusions {1: [3]} — 1 and 3 cannot be combined
    let exclusions = recs.with_context(vals! {"test_exclusions": v!({"1": v!([3])})});
    let per_line = v!([v!([1, 2]), v!([3, 4])]);
    let ret = call_on_class(&exclusions, "_cartesian_product", &[per_line], &Object::new())
        .await
        .unwrap();
    let Ret::Value(combinations) = ret else { panic!("expected a list of combinations") };
    let ids_of_combination = |value: &Value| -> Vec<i64> {
        value.as_slice().map(|items| items.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
    };
    let combinations: Vec<Vec<i64>> =
        combinations.as_slice().expect("a list").iter().map(ids_of_combination).collect();
    // (1, 3) is pruned; the walk yields (1, 4), (2, 3) and (2, 4)
    assert_eq!(combinations, vec![vec![1, 4], vec![2, 3], vec![2, 4]]);
}

#[tokio::test]
async fn test_cartesian_product_of_lines_without_values() {
    let recs = test_recs().browse([1]);
    // no line at all: no combination (Python `if not ...: return`)
    let ret = call_on_class(&recs, "_cartesian_product", &[v!([])], &Object::new()).await.unwrap();
    let Ret::Value(combinations) = ret else { panic!("expected a list") };
    assert!(combinations.as_slice().expect("a list").is_empty());
    // lines all empty: the single empty combination (the multi-checkbox shape)
    let ret = call_on_class(&recs, "_cartesian_product", &[v!([v!([]), v!([])])], &Object::new())
        .await
        .unwrap();
    let Ret::Value(combinations) = ret else { panic!("expected a list") };
    let items = combinations.as_slice().expect("a list");
    assert_eq!(items.len(), 1);
    // an empty combination crosses as the falsy `False`
    assert!(
        items[0].as_slice().map(|ids| ids.is_empty()).unwrap_or(!items[0].is_truthy()),
        "the empty combination crosses as [] or False"
    );
}

#[tokio::test]
async fn test_get_possible_combinations() {
    let recs = test_recs();
    let template = seed_attribute_fixture(&recs).await;
    // Python: all_exclusions {1: [3]} — 1 and 3 cannot be combined
    let template = template.with_context(vals! {"test_exclusions": v!({"1": v!([3])})});
    let ret = call_on_class(&template, "_get_possible_combinations", &[], &Object::new())
        .await
        .unwrap();
    let Ret::Value(combinations) = ret else { panic!("expected a list of combinations") };
    let ids_of_combination = |value: &Value| -> Vec<i64> {
        value.as_slice().map(|items| items.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
    };
    let combinations: Vec<Vec<i64>> =
        combinations.as_slice().expect("a list").iter().map(ids_of_combination).collect();
    assert_eq!(combinations, vec![vec![1, 4], vec![2, 3], vec![2, 4]]);

    // an archived template yields nothing (the generator `return`s)
    seed(&template, vals! {"active": false}.into()).await;
    let ret = call_on_class(&template, "_get_possible_combinations", &[], &Object::new())
        .await
        .unwrap();
    let Ret::Value(combinations) = ret else { panic!("expected a list") };
    assert!(combinations.as_slice().expect("a list").is_empty());
}

#[tokio::test]
async fn test_get_possible_combinations_with_necessary_values_and_exclusions() {
    let recs = test_recs();
    let template = seed_attribute_fixture(&recs).await;
    // values 1 and 3 are impossible: every combination containing one of them
    // is rejected
    let template = template.with_context(vals! {"test_impossible": v!([1, 3])});
    // `necessary_values` = ptav 2: the combinations are built from the values
    // of the other lines (attribute line 11 only), each completed with 2
    let ret = call_on_class(
        &template,
        "_get_possible_combinations",
        &[],
        &vals! {"necessary_values": v!([2])},
    )
    .await
    .unwrap();
    let Ret::Value(combinations) = ret else { panic!("expected a list of combinations") };
    let ids_of_combination = |value: &Value| -> Vec<i64> {
        value.as_slice().map(|items| items.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
    };
    let combinations: Vec<Vec<i64>> =
        combinations.as_slice().expect("a list").iter().map(ids_of_combination).collect();
    // (3, 2) contains the impossible 3, (4, 2) is possible
    assert_eq!(combinations, vec![vec![4, 2]]);
}

#[tokio::test]
async fn test_get_first_possible_combination_and_first_available() {
    let recs = test_recs();
    let template = seed_attribute_fixture(&recs).await;
    // Python: all_exclusions {1: [3]} — 1 and 3 cannot be combined
    let template = template.with_context(vals! {"test_exclusions": v!({"1": v!([3])})});
    let ret = call_on_class(&template, "_get_first_possible_combination", &[], &Object::new())
        .await
        .unwrap();
    assert_eq!(ids_of(&ret), vec![1, 4]);
    // `_get_first_available_combination` is the override point delegating to
    // the first possible combination
    let ret = call_on_class(&template, "_get_first_available_combination", &[], &Object::new())
        .await
        .unwrap();
    assert_eq!(ids_of(&ret), vec![1, 4]);

    // a template without attribute lines: the empty combination is the first
    // (possible) one
    let bare = test_recs().browse([1]);
    seed(&bare, vals! {"active": true, "valid_product_template_attribute_line_ids": v!([])}.into()).await;
    let ret = call_on_class(&bare, "_get_first_possible_combination", &[], &Object::new())
        .await
        .unwrap();
    assert!(ids_of(&ret).is_empty());
}

#[tokio::test]
async fn test_get_closest_possible_combinations_shrink() {
    let recs = test_recs();
    let template = seed_attribute_fixture(&recs).await;
    // values 1 and 3 can never be part of a possible combination: the closest
    // combinations to [1, 3] drop 1 (no result for [1]), then 3, and complete
    // from the empty combination with (2, 4)
    let template = template.with_context(vals! {"test_impossible": v!([1, 3])});
    let ret = call_on_class(
        &template,
        "_get_closest_possible_combinations",
        &[v!([1, 3])],
        &Object::new(),
    )
    .await
    .unwrap();
    let Ret::Value(combinations) = ret else { panic!("expected a list of combinations") };
    let ids_of_combination = |value: &Value| -> Vec<i64> {
        value.as_slice().map(|items| items.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
    };
    let combinations: Vec<Vec<i64>> =
        combinations.as_slice().expect("a list").iter().map(ids_of_combination).collect();
    assert_eq!(combinations, vec![vec![2, 4]]);

    // `_get_closest_possible_combination` is the first of the generator
    let ret = call_on_class(
        &template,
        "_get_closest_possible_combination",
        &[v!([1, 3])],
        &Object::new(),
    )
    .await
    .unwrap();
    assert_eq!(ids_of(&ret), vec![2, 4]);
}

#[tokio::test]
async fn test_get_variant_id_for_combination_searches() {
    let recs = test_recs().browse([1]);
    // over the null cursor the product.product search finds nothing: the id is
    // False (Python `search(..., limit=1).id`)
    let ret = call_on_class(&recs, "_get_variant_id_for_combination", &[v!([1, 4])], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert!(!value.is_truthy());
    // the empty combination searches the no-indices variant
    let ret = call_on_class(&recs, "_get_variant_id_for_combination", &[v!([])], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert!(!value.is_truthy());
}

#[tokio::test]
async fn test_create_product_variant_activates_the_archived_variant() {
    let recs = test_recs().browse([1]);
    // the stub `_get_variant_for_combination` answers variant 77, archived,
    // the template has dynamic attributes and the combination is possible:
    // the variant is activated and returned
    let template = recs.with_context(vals! {"test_variant_ids": v!([77]), "test_dynamic": true});
    let variant = template.env().model("product.product").browse([77]);
    seed(&variant, vals! {"active": false}.into()).await;
    let ret = call_on_class(&template, "_create_product_variant", &[v!([1, 4])], &Object::new())
        .await
        .unwrap();
    assert_eq!(ids_of(&ret), vec![77]);
    let Ret::Records(variant) = &ret else { unreachable!() };
    assert!(variant.get("active").await.expect("active in cache").is_truthy());
}

#[tokio::test]
async fn test_create_product_variant_without_dynamic_attributes() {
    let recs = test_recs().browse([1]);
    // a non-dynamic template: the empty product.product recordset (the Python
    // logs a warning when `log_warning` is set)
    seed(&recs, vals! {"active": true, "valid_product_template_attribute_line_ids": v!([])}.into()).await;
    let template = recs.with_context(vals! {"test_dynamic": false});
    let ret = call_on_class(
        &template,
        "_create_product_variant",
        &[v!([1, 4])],
        &vals! {"log_warning": true},
    )
    .await
    .unwrap();
    assert!(ids_of(&ret).is_empty());
    // and `_get_first_possible_variant_id` answers False
    let ret = call_on_class(&template, "_get_first_possible_variant_id", &[], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert!(!value.is_truthy());
}

#[tokio::test]
async fn test_demo_configure_variants_without_the_demo_record() {
    let recs = test_recs();
    // over the null cursor the env.ref lookup finds no record: the setup does
    // nothing
    let ret = call_on_class(&recs, "_demo_configure_variants", &[], &Object::new()).await;
    assert!(matches!(ret, Ok(Ret::None)), "_demo_configure_variants returned {ret:?}");
}
