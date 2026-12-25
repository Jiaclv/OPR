//! Tests of unit product-wiz-product_label_layout: the registration tables of
//! the two wizards, the layout dimensions, the xml ids, the label requests
//! and the messages (`product_label_layout.py` and
//! `update_product_attribute_value.py`, the parts that need no database — the
//! fixture runs over a null cursor and seeds the caches of the browsed
//! records).

use std::collections::HashMap;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldArgs, FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method::{Method, MethodCtx, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

use super::defs;
use super::label_layout::{records_of_value, ProductLabelLayout};
use super::update_attribute_value::UpdateProductAttributeValue;

// ---------------------------------------------------------------------------
// Test stubs of the cross-model methods the bodies call dynamically
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// Test stub of `res.users._get_company_ids`: the current companies of the
    /// test (the `test_company_ids` context key, default `[1]`).
    async fn stub_get_company_ids(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(
            recs.env().context().get("test_company_ids").cloned().unwrap_or_else(|| v!([1])),
        ))
    }
}

odoo_orm::method! {
    /// Test stub of `product.product._get_base_unit_price(price)`: the price
    /// per base unit, half of the price here.
    async fn stub_get_base_unit_price(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let price = args.first().and_then(Value::to_f64).unwrap_or(0.0);
        Ok(Ret::Value(Value::from(price / 2.0)))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.default.set(model, field, value, user_id=...)`: a no-op
    /// answering `True` like the Python method.
    async fn stub_ir_default_set(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.default._get_model_defaults(model)`: no default.
    async fn stub_get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!({})))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.model.data._xmlid_to_res_model_res_id(xmlid)`: the
    /// label pdf report action for every xmlid.
    async fn stub_xmlid_to_res_model_res_id(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(["ir.actions.report", 5])))
    }
}

odoo_orm::method! {
    /// Test stub of `product.pricelist._get_product_price(product, quantity,
    /// uom=..., currency=...)`: twice the quantity.
    async fn stub_get_product_price(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let quantity = args.get(1).and_then(Value::to_f64).unwrap_or(0.0);
        Ok(Ret::Value(Value::from(quantity * 2.0)))
    }
}

odoo_orm::method! {
    /// Test stub of `res.currency.format(amount)`: `"<amount> EUR"`.
    async fn stub_currency_format(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let amount = args.first().and_then(Value::to_f64).unwrap_or(0.0);
        Ok(Ret::Value(Value::from(format!("{amount} EUR"))))
    }
}

odoo_orm::method! {
    /// Test stub of `res.groups._is_feature_enabled(feature)`: the
    /// `test_features` context key, a list of enabled feature names.
    async fn stub_feature_enabled(recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let feature = args.first().and_then(Value::as_str).unwrap_or("");
        let enabled = recs
            .env()
            .context()
            .get("test_features")
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(Value::as_str).any(|name| name == feature))
            .unwrap_or(false);
        Ok(Ret::Value(Value::from(enabled)))
    }
}

// ---------------------------------------------------------------------------
// The fixture
// ---------------------------------------------------------------------------

/// A `ModelClass` with the given fields and method chains (the unit methods,
/// then the stubs, then the BaseModel implementations).
fn class(name: &str, meta: ModelMeta, fields: Vec<FieldDef>, methods: Vec<Method>) -> ModelClass {
    let mut class = ModelClass::new(name, meta);
    let mut all_fields = fields;
    let mut id_field = FieldDef::id();
    id_field.setup_attrs(name, "id");
    all_fields.push(id_field);
    // the log-access columns a `_log_access = True` model stamps on writes
    all_fields.extend([
        FieldDef::many2one("create_uid", "res.users"),
        FieldDef::datetime("create_date"),
        FieldDef::many2one("write_uid", "res.users"),
        FieldDef::datetime("write_date"),
    ]);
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

/// The fixture registry: the two wizards and the comodels their bodies touch.
fn test_registry() -> Arc<Registry> {
    let mut registry = Registry::init("product_label_layout_tests", Vec::new());
    registry.set_model(
        "product.label.layout",
        Arc::new(class(
            "product.label.layout",
            ProductLabelLayout.meta(),
            // the m2m selections get explicit relation tables and columns (the
            // registry computes the implicit ones of the Python
            // `relation=False` form)
            ProductLabelLayout
                .fields()
                .into_iter()
                .map(|mut field| {
                    if let FieldArgs::Many2many { relation, column1, column2, .. } = &mut field.args {
                        if relation.as_deref().is_none_or(str::is_empty) {
                            *relation = Some(format!("product_label_layout_{}_rel", field.name));
                        }
                        if column1.as_deref().is_none_or(str::is_empty) {
                            *column1 = Some("wizard_id".to_string());
                        }
                        if column2.as_deref().is_none_or(str::is_empty) {
                            *column2 = Some(format!("{}_id", field.name));
                        }
                    }
                    field
                })
                .collect(),
            ProductLabelLayout.methods(),
        )),
    );
    registry.set_model(
        "update.product.attribute.value",
        Arc::new(class(
            "update.product.attribute.value",
            UpdateProductAttributeValue.meta(),
            UpdateProductAttributeValue.fields(),
            UpdateProductAttributeValue.methods(),
        )),
    );
    registry.set_model(
        "res.users",
        Arc::new(class(
            "res.users",
            ModelMeta::new("res.users"),
            Vec::new(),
            vec![Method::new("_get_company_ids", stub_get_company_ids)],
        )),
    );
    registry.set_model(
        "res.company",
        Arc::new(class("res.company", ModelMeta::new("res.company"), Vec::new(), Vec::new())),
    );
    registry.set_model(
        "res.partner",
        Arc::new(class(
            "res.partner",
            ModelMeta::new("res.partner"),
            vec![FieldDef::char("name"), FieldDef::boolean("active")],
            Vec::new(),
        )),
    );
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
        "res.currency",
        Arc::new(class(
            "res.currency",
            ModelMeta::new("res.currency"),
            vec![FieldDef::char("name")],
            vec![Method::new("format", stub_currency_format)],
        )),
    );
    registry.set_model(
        "decimal.precision",
        Arc::new(class("decimal.precision", ModelMeta::new("decimal.precision"), Vec::new(), Vec::new())),
    );
    registry.set_model(
        "ir.default",
        Arc::new(class(
            "ir.default",
            ModelMeta::new("ir.default"),
            Vec::new(),
            vec![
                Method::new("set", stub_ir_default_set).model(),
                Method::new("_get_model_defaults", stub_get_model_defaults).model(),
            ],
        )),
    );
    registry.set_model(
        "ir.model.data",
        Arc::new(class(
            "ir.model.data",
            ModelMeta::new("ir.model.data"),
            Vec::new(),
            vec![Method::new("_xmlid_to_res_model_res_id", stub_xmlid_to_res_model_res_id)],
        )),
    );
    registry.set_model(
        "product.pricelist",
        Arc::new(class(
            "product.pricelist",
            ModelMeta::new("product.pricelist"),
            vec![FieldDef::many2one("currency_id", "res.currency")],
            vec![Method::new("_get_product_price", stub_get_product_price)],
        )),
    );
    registry.set_model(
        "product.product",
        Arc::new(class(
            "product.product",
            ModelMeta::new("product.product"),
            vec![
                FieldDef::char("name"),
                FieldDef::char("display_name"),
                FieldDef::char("barcode"),
                FieldDef::char("default_code"),
                FieldDef::boolean("is_product_variant"),
                FieldDef::float("base_unit_count"),
                FieldDef::char("base_unit_name"),
                FieldDef::many2one("product_tmpl_id", "product.template"),
                FieldDef::one2many("product_variant_ids", "product.product", "product_tmpl_id"),
                FieldDef::many2one("uom_id", "uom.uom"),
                FieldDef::many2many("uom_ids", "uom.uom", "", "", ""),
                FieldDef::many2one("currency_id", "res.currency"),
                FieldDef::one2many("seller_ids", "product.supplierinfo", "product_id"),
                FieldDef::one2many("product_uom_ids", "product.uom", "product_id"),
            ],
            vec![Method::new("_get_base_unit_price", stub_get_base_unit_price)],
        )),
    );
    registry.set_model(
        "product.template",
        Arc::new(class(
            "product.template",
            ModelMeta::new("product.template"),
            vec![
                FieldDef::char("name"),
                FieldDef::many2one("uom_id", "uom.uom"),
                FieldDef::many2many("uom_ids", "uom.uom", "", "", ""),
                FieldDef::many2one("company_id", "res.company"),
                FieldDef::one2many("product_variant_ids", "product.product", "product_tmpl_id"),
                FieldDef::one2many("seller_ids", "product.supplierinfo", "product_tmpl_id"),
                FieldDef::one2many("attribute_line_ids", "product.template.attribute.line", "product_tmpl_id"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "product.uom",
        Arc::new(class(
            "product.uom",
            ModelMeta::new("product.uom"),
            vec![
                FieldDef::char("barcode"),
                FieldDef::many2one("uom_id", "uom.uom"),
                FieldDef::many2one("product_id", "product.product"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model("uom.uom", Arc::new(class("uom.uom", ModelMeta::new("uom.uom"), Vec::new(), Vec::new())));
    registry.set_model(
        "product.supplierinfo",
        Arc::new(class(
            "product.supplierinfo",
            ModelMeta::new("product.supplierinfo"),
            vec![FieldDef::many2one("product_id", "product.product"), FieldDef::many2one("uom_id", "uom.uom")],
            Vec::new(),
        )),
    );
    registry.set_model(
        "product.attribute.value",
        Arc::new(class(
            "product.attribute.value",
            ModelMeta::new("product.attribute.value"),
            vec![
                FieldDef::char("name"),
                FieldDef::many2one("attribute_id", "product.attribute"),
                FieldDef::float("default_extra_price"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "product.attribute",
        Arc::new(class("product.attribute", ModelMeta::new("product.attribute"), Vec::new(), Vec::new())),
    );
    registry.set_model(
        "product.template.attribute.line",
        Arc::new(class(
            "product.template.attribute.line",
            ModelMeta::new("product.template.attribute.line"),
            vec![
                FieldDef::many2one("attribute_id", "product.attribute"),
                FieldDef::many2many("value_ids", "product.attribute.value", "", "", ""),
                FieldDef::many2one("product_tmpl_id", "product.template"),
                FieldDef::many2one("company_id", "res.company"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "product.template.attribute.value",
        Arc::new(class(
            "product.template.attribute.value",
            ModelMeta::new("product.template.attribute.value"),
            vec![
                FieldDef::many2one("product_attribute_value_id", "product.attribute.value"),
                FieldDef::many2one("product_tmpl_id", "product.template"),
                FieldDef::float("price_extra"),
            ],
            Vec::new(),
        )),
    );
    Arc::new(registry)
}

/// A `product.label.layout` recordset of the fixture.
fn test_wizard() -> Records {
    odoo_orm::environments::Environment::null_cursor(test_registry()).model("product.label.layout")
}

/// An `update.product.attribute.value` recordset of the fixture.
fn test_update_wizard() -> Records {
    odoo_orm::environments::Environment::null_cursor(test_registry())
        .model("update.product.attribute.value")
}

/// Seed the cache of a recordset (`update_cache(values, validate=False)`).
async fn seed(recs: &Records, values: Object) {
    recs.update_cache(values, false).await.expect("seed the cache");
}

/// Seed the selection many2manys and the packaging of a label wizard with
/// empty values (an unseeded relational field would fetch through a relation
/// table or a missing row).
async fn seed_wizard_selections(wizard: &Records) {
    seed(
        wizard,
        vals! {
            "product_ids": v!([]),
            "product_tmpl_ids": v!([]),
            "product_uom_ids": v!([]),
            "available_packaging_ids": v!([]),
            "packaging_id": false,
            "pricelist_id": false,
        }
        .into(),
    )
    .await;
}

/// Invoke a method through the class chain (like `recs.call`).
async fn call_on_class(recs: &Records, name: &str, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
    let class = recs.env().registry().get_model(recs.model_name())?;
    let chain = class
        .method_chain(name)
        .ok_or_else(|| OdooError::internal(format!("method {name} not registered")))?;
    let func = chain.get(0).expect("non-empty chain").func;
    let mut cx = MethodCtx::new(Arc::clone(chain), 0);
    func(recs, args, kwargs, &mut cx).await
}

// ---------------------------------------------------------------------------
// The registration tables
// ---------------------------------------------------------------------------

#[test]
fn test_defs_lists_both_wizards_in_python_file_order() {
    let defs = defs();
    let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
    assert_eq!(
        names,
        vec![
            Some("product.label.layout".to_string()),
            Some("update.product.attribute.value".to_string()),
        ]
    );
    // both are transient models
    assert!(defs.iter().all(|def| def.meta().transient));
    assert!(defs.iter().all(|def| def.module() == "product"));
}

#[test]
fn test_label_layout_fields_match_the_python_definitions() {
    let meta = ProductLabelLayout.meta();
    assert_eq!(meta.name.as_deref(), Some("product.label.layout"));
    assert_eq!(meta.description.as_deref(), Some("Choose the sheet layout to print the labels"));

    let fields = ProductLabelLayout.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "barcode_format",
            "print_format",
            "zpl_template",
            "zpl_preview",
            "with_price",
            "custom_quantity",
            "product_ids",
            "product_tmpl_ids",
            "product_uom_ids",
            "available_packaging_ids",
            "packaging_id",
            "extra_html",
            "rows",
            "columns",
            "pricelist_id",
        ]
    );
    let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    // barcode_format: the two options, default 'barcode'
    let barcode_format = field("barcode_format");
    let FieldArgs::Selection { selection, .. } = &barcode_format.args else { panic!("barcode_format is a selection") };
    match selection.as_ref().expect("a selection") {
        SelectionSpec::Static(options) => {
            assert_eq!(
                options.iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>(),
                vec!["barcode", "qr"]
            );
        }
        _ => panic!("barcode_format has a static selection"),
    }
    assert!(matches!(barcode_format.default, Some(MethodSpec::Static(ref value)) if value.as_str() == Some("barcode")));
    // print_format: the five options, default '2x7', required
    let print_format = field("print_format");
    let FieldArgs::Selection { selection, .. } = &print_format.args else { panic!("print_format is a selection") };
    match selection.as_ref().expect("a selection") {
        SelectionSpec::Static(options) => {
            assert_eq!(
                options.iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>(),
                vec!["dymo", "2x7", "4x7", "4x12", "zpl"]
            );
        }
        _ => panic!("print_format has a static selection"),
    }
    assert!(matches!(print_format.default, Some(MethodSpec::Static(ref value)) if value.as_str() == Some("2x7")));
    assert_eq!(print_format.required, Some(true));
    // zpl_preview: the image default is the `_get_zpl_label_placeholder` method
    let zpl_preview = field("zpl_preview");
    assert!(matches!(&zpl_preview.default, Some(MethodSpec::Name("_get_zpl_label_placeholder"))));
    assert_eq!(zpl_preview.readonly, Some(true));
    // custom_quantity: default 1, required
    let custom_quantity = field("custom_quantity");
    assert!(matches!(custom_quantity.default, Some(MethodSpec::Static(ref value)) if value.to_i64() == Some(1)));
    assert_eq!(custom_quantity.required, Some(true));
    // packaging_id: the domain expression on the computed packaging ids
    let packaging_id = field("packaging_id");
    let FieldArgs::Many2one { domain, .. } = &packaging_id.args else { panic!("packaging_id is a many2one") };
    assert!(matches!(domain, odoo_orm::fields::DomainSpec::Expr(expr) if expr == "[('id', 'in', available_packaging_ids)]"));
    // rows / columns: the dimensions compute
    assert_eq!(field("rows").compute.as_ref().and_then(|c| c.as_name()), Some("_compute_dimensions"));
    assert_eq!(field("columns").compute.as_ref().and_then(|c| c.as_name()), Some("_compute_dimensions"));
}

#[test]
fn test_label_layout_methods_registered_in_python_order() {
    let names: Vec<&str> = ProductLabelLayout.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_get_zpl_label_placeholder",           // product_label_layout.py:13
            "_get_available_packagings",            // :51
            "_compute_available_packaging_ids",     // :84
            "_compute_dimensions",                  // :89
            "_get_label_template_xml_id",           // :98
            "_get_report_xml_id",                   // :103
            "_get_packaging_barcode",               // :111
            "_get_label_requests",                  // :116
            "_prepare_label_values",                // :143
            "_prepare_report_data",                 // :170
            "_save_user_defaults",                  // :186
            "process",                              // :192
        ]
    );
    let flags_of = |name: &str| {
        ProductLabelLayout
            .methods()
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.flags.clone())
            .unwrap()
    };
    // @api.model
    assert!(flags_of("_get_zpl_label_placeholder").model);
    // @api.depends(...)
    assert_eq!(
        flags_of("_compute_available_packaging_ids").depends,
        vec!["product_ids", "product_tmpl_ids", "product_uom_ids"]
    );
    assert_eq!(flags_of("_compute_dimensions").depends, vec!["print_format"]);
}

#[test]
fn test_update_attribute_value_tables() {
    let meta = UpdateProductAttributeValue.meta();
    assert_eq!(meta.name.as_deref(), Some("update.product.attribute.value"));
    assert_eq!(meta.description.as_deref(), Some("Update product attribute value"));

    let fields = UpdateProductAttributeValue.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["attribute_value_id", "mode", "message", "product_count"]);
    let mode = fields.iter().find(|f| f.name == "mode").unwrap();
    let FieldArgs::Selection { selection, .. } = &mode.args else { panic!("mode is a selection") };
    match selection.as_ref().expect("a selection") {
        SelectionSpec::Static(options) => {
            assert_eq!(
                options.iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>(),
                vec!["add", "update_extra_price"]
            );
        }
        _ => panic!("mode has a static selection"),
    }

    let names: Vec<&str> = UpdateProductAttributeValue.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_compute_message",                        // update_product_attribute_value.py:23
            "_compute_product_count",                  // :39
            "action_confirm",                          // :52
            "_add_value_to_existing_attribute_lines",  // :59
            "_update_extra_price_on_existing_products", // :67
        ]
    );
    let flags_of = |name: &str| {
        UpdateProductAttributeValue
            .methods()
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.flags.clone())
            .unwrap()
    };
    assert_eq!(
        flags_of("_compute_message").depends,
        vec!["product_count", "mode", "attribute_value_id"]
    );
    assert_eq!(flags_of("_compute_product_count").depends, vec!["mode"]);
}

// ---------------------------------------------------------------------------
// The bodies
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_dimensions() {
    let wizard = test_wizard().browse([1]);
    seed(&wizard, vals! {"print_format": "4x7"}.into()).await;
    call_on_class(&wizard, "_compute_dimensions", &[], &Object::new()).await.unwrap();
    assert_eq!(wizard.get("columns").await.unwrap().as_i64(), Some(4));
    assert_eq!(wizard.get("rows").await.unwrap().as_i64(), Some(7));
    // a non-grid format: one label per sheet
    seed(&wizard, vals! {"print_format": "dymo"}.into()).await;
    call_on_class(&wizard, "_compute_dimensions", &[], &Object::new()).await.unwrap();
    assert_eq!(wizard.get("columns").await.unwrap().as_i64(), Some(1));
    assert_eq!(wizard.get("rows").await.unwrap().as_i64(), Some(1));
    // the '2x7' default
    seed(&wizard, vals! {"print_format": "2x7"}.into()).await;
    call_on_class(&wizard, "_compute_dimensions", &[], &Object::new()).await.unwrap();
    assert_eq!(wizard.get("columns").await.unwrap().as_i64(), Some(2));
    assert_eq!(wizard.get("rows").await.unwrap().as_i64(), Some(7));
}

#[tokio::test]
async fn test_get_label_template_xml_id() {
    let wizard = test_wizard().browse([1]);
    seed(&wizard, vals! {"barcode_format": "barcode", "print_format": "2x7", "zpl_template": "normal"}.into())
        .await;
    let ret = call_on_class(&wizard, "_get_label_template_xml_id", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_str(), Some("product.barcode_2x7_label"));
    // the zpl format takes the zpl template as the label size
    seed(&wizard, vals! {"print_format": "zpl", "zpl_template": "jewelry"}.into()).await;
    let ret = call_on_class(&wizard, "_get_label_template_xml_id", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_str(), Some("product.barcode_jewelry_label"));
}

#[tokio::test]
async fn test_get_report_xml_id() {
    let wizard = test_wizard().browse([1]);
    seed(&wizard, vals! {"print_format": "2x7"}.into()).await;
    let ret = call_on_class(&wizard, "_get_report_xml_id", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_str(), Some("product.action_report_product_label_pdf"));
    seed(&wizard, vals! {"print_format": "dymo"}.into()).await;
    let ret = call_on_class(&wizard, "_get_report_xml_id", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_str(), Some("product.action_report_product_label_dymo"));
    seed(&wizard, vals! {"print_format": "zpl"}.into()).await;
    let ret = call_on_class(&wizard, "_get_report_xml_id", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_str(), Some("product.report_product_template_label_zpl"));
}

#[tokio::test]
async fn test_prepare_report_data_requires_a_positive_quantity() {
    let wizard = test_wizard().browse([1]);
    seed(&wizard, vals! {"custom_quantity": 0}.into()).await;
    let ret = call_on_class(&wizard, "_prepare_report_data", &[], &Object::new()).await;
    let err = ret.err().expect("a zero quantity raises");
    assert!(err.to_string().contains("You need to set a positive quantity."), "{err}");
}

#[tokio::test]
async fn test_get_label_requests_requires_records() {
    let wizard = test_wizard().browse([1]);
    seed_wizard_selections(&wizard).await;
    seed(&wizard, vals! {"custom_quantity": 2}.into()).await;
    let ret = call_on_class(&wizard, "_get_label_requests", &[], &Object::new()).await;
    let err = ret.err().expect("an empty selection raises");
    assert!(err.to_string().contains("No product to print"), "{err}");
}

#[tokio::test]
async fn test_get_label_requests_of_products() {
    let wizard = test_wizard().browse([1]);
    let product = wizard.env().model("product.product").browse([30]);
    seed(&product, vals! {"barcode": "ABC"}.into()).await;
    seed_wizard_selections(&wizard).await;
    seed(&wizard, vals! {"custom_quantity": 3, "product_ids": v!([30])}.into()).await;
    let ret = call_on_class(&wizard, "_get_label_requests", &[], &Object::new()).await.unwrap();
    let Ret::Value(requests) = ret else { panic!("expected a list") };
    let items = requests.as_slice().expect("a list");
    assert_eq!(items.len(), 1);
    // the product crosses as the polymorphic {"model", "ids"} object
    let product_value = items[0].get("product").cloned().unwrap_or(Value::Null);
    let browsed = records_of_value(&wizard, &product_value, "product.product");
    assert_eq!(browsed.model_name(), "product.product");
    assert_eq!(browsed.int_ids().unwrap(), vec![30]);
    assert_eq!(items[0].get("barcode_value").and_then(Value::as_str), Some("ABC"));
    assert_eq!(items[0].get("copies").and_then(Value::as_i64), Some(3));
    assert!(!items[0].get("packaging").cloned().unwrap_or(v!(true)).is_truthy());
}

#[tokio::test]
async fn test_prepare_report_data_builds_the_labels() {
    let wizard = test_wizard().browse([1]);
    let product = wizard.env().model("product.product").browse([30]);
    seed(
        &product,
        vals! {
            "barcode": "ABC",
            "name": "Desk",
            "display_name": "Desk",
            "default_code": false,
            "is_product_variant": true,
            "currency_id": 1,
            "base_unit_count": false,
            "base_unit_name": false,
        }
        .into(),
    )
    .await;
    let currency = wizard.env().model("res.currency").browse([1]);
    seed(&currency, vals! {"name": "EUR"}.into()).await;
    seed_wizard_selections(&wizard).await;
    seed(
        &wizard,
        vals! {
            "custom_quantity": 2,
            "product_ids": v!([30]),
            "with_price": false,
            "barcode_format": "barcode",
            "print_format": "2x7",
            "zpl_template": "normal",
            "rows": 7,
            "columns": 2,
            "extra_html": "",
            "pricelist_id": false,
            "packaging_id": false,
        }
        .into(),
    )
    .await;
    let ret = call_on_class(&wizard, "_prepare_report_data", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a pair") };
    let parts = value.as_slice().expect("a pair");
    assert_eq!(parts[0].as_str(), Some("product.action_report_product_label_pdf"));
    let data = parts[1].as_object().expect("the report data");
    let labels = data.get("labels").and_then(Value::as_slice).expect("the labels");
    assert_eq!(labels.len(), 1);
    let label = labels[0].as_object().expect("a label");
    assert_eq!(label.get("barcode_type").and_then(Value::as_str), Some("barcode"));
    assert_eq!(label.get("barcode_value").and_then(Value::as_str), Some("ABC"));
    assert_eq!(label.get("copies").and_then(Value::as_i64), Some(2));
    assert_eq!(label.get("name").and_then(Value::as_str), Some("Desk"));
    assert_eq!(label.get("reference").and_then(Value::as_str), Some(""));
    assert_eq!(label.get("primary_value").and_then(Value::as_str), Some(""));
    assert_eq!(label.get("secondary_value").and_then(Value::as_str), Some(""));
    assert_eq!(data.get("label_template").and_then(Value::as_str), Some("product.barcode_2x7_label"));
    let layout = data.get("layout").and_then(Value::as_object).expect("the layout");
    assert_eq!(layout.get("rows").and_then(Value::as_i64), Some(7));
    assert_eq!(layout.get("columns").and_then(Value::as_i64), Some(2));
}

#[tokio::test]
async fn test_prepare_label_values_with_price() {
    let wizard = test_wizard().browse([1]);
    let product = wizard.env().model("product.product").browse([30]);
    seed(
        &product,
        vals! {
            "barcode": false,
            "name": "Desk",
            "display_name": "Desk",
            "default_code": "DESK-1",
            "is_product_variant": true,
            "currency_id": 1,
            "base_unit_count": 2.0,
            "base_unit_name": "Units",
        }
        .into(),
    )
    .await;
    let currency = wizard.env().model("res.currency").browse([1]);
    seed(&currency, vals! {"name": "EUR"}.into()).await;
    let pricelist = wizard.env().model("product.pricelist").browse([4]);
    seed(&pricelist, vals! {"currency_id": 1}.into()).await;
    seed(
        &wizard,
        vals! {
            "with_price": true,
            "barcode_format": "qr",
            "pricelist_id": 4,
            "custom_quantity": 1,
            "packaging_id": false,
            "extra_html": "",
        }
        .into(),
    )
    .await;
    // the stub pricelist returns `2 * quantity` = 2.0; the feature is enabled
    let wizard = wizard.with_context(vals! {"test_features": v!(["product.group_show_uom_price"])});
    let ret = call_on_class(
        &wizard,
        "_prepare_label_values",
        &[],
        &vals! {
            "product": vals! {"model": "product.product", "ids": v!([30])},
            "barcode_value": false,
            "copies": 1,
            "packaging": false,
        },
    )
    .await
    .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let label = value.as_object().expect("a label");
    // barcode_type of the qr format, the empty barcode
    assert_eq!(label.get("barcode_type").and_then(Value::as_str), Some("datamatrix"));
    assert_eq!(label.get("barcode_value").and_then(Value::as_str), Some(""));
    // primary_value: the stub `currency.format` of the price 2.0
    assert_eq!(label.get("primary_value").and_then(Value::as_str), Some("2 EUR"));
    // secondary_value: the stub `currency.format` of the unit price (2 / 2 = 1)
    assert_eq!(label.get("secondary_value").and_then(Value::as_str), Some("1 EUR"));
    assert_eq!(label.get("secondary_value_suffix").and_then(Value::as_str), Some("/Units"));
    assert_eq!(label.get("reference").and_then(Value::as_str), Some("DESK-1"));
}

// ---------------------------------------------------------------------------
// update.product.attribute.value
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_update_wizard_compute_message() {
    let wizard = test_update_wizard().browse([1]);
    let value = wizard.env().model("product.attribute.value").browse([40]);
    seed(&value, vals! {"name": "Black"}.into()).await;
    seed(
        &wizard,
        vals! {"attribute_value_id": 40, "mode": "add", "product_count": 3}.into(),
    )
    .await;
    call_on_class(&wizard, "_compute_message", &[], &Object::new()).await.unwrap();
    assert_eq!(
        wizard.get("message").await.unwrap().as_str(),
        Some("You are about to add the value \"Black\" to 3 products.")
    );
    seed(&wizard, vals! {"mode": "update_extra_price"}.into()).await;
    call_on_class(&wizard, "_compute_message", &[], &Object::new()).await.unwrap();
    assert_eq!(
        wizard.get("message").await.unwrap().as_str(),
        Some("You are about to update the extra price of 3 products.")
    );
    // no mode: the empty message
    seed(&wizard, vals! {"mode": false}.into()).await;
    call_on_class(&wizard, "_compute_message", &[], &Object::new()).await.unwrap();
    assert_eq!(wizard.get("message").await.unwrap().as_str(), Some(""));
}

#[tokio::test]
async fn test_update_wizard_compute_product_count() {
    let wizard = test_update_wizard().browse([1]);
    // over the null cursor the search finds no template
    let value = wizard.env().model("product.attribute.value").browse([40]);
    seed(&value, vals! {"attribute_id": 9}.into()).await;
    seed(&wizard, vals! {"attribute_value_id": 40, "mode": "add"}.into()).await;
    call_on_class(&wizard, "_compute_product_count", &[], &Object::new()).await.unwrap();
    assert_eq!(wizard.get("product_count").await.unwrap().as_i64(), Some(0));
    // no mode: the count stays at 0 without searching
    seed(&wizard, vals! {"mode": false, "product_count": 5}.into()).await;
    call_on_class(&wizard, "_compute_product_count", &[], &Object::new()).await.unwrap();
    assert_eq!(wizard.get("product_count").await.unwrap().as_i64(), Some(0));
}

#[tokio::test]
async fn test_update_wizard_action_confirm_runs_the_selected_action() {
    let wizard = test_update_wizard().browse([1]);
    let value = wizard.env().model("product.attribute.value").browse([40]);
    seed(&value, vals! {"attribute_id": 9, "default_extra_price": 5.0}.into()).await;
    seed(&wizard, vals! {"attribute_value_id": 40, "mode": "add"}.into()).await;
    // the searches over the null cursor find no line: the writes are no-ops
    let ret = call_on_class(&wizard, "action_confirm", &[], &Object::new()).await;
    assert!(matches!(ret, Ok(Ret::None)), "action_confirm returned {ret:?}");
    seed(&wizard, vals! {"mode": "update_extra_price"}.into()).await;
    let ret = call_on_class(&wizard, "action_confirm", &[], &Object::new()).await;
    assert!(matches!(ret, Ok(Ret::None)), "action_confirm returned {ret:?}");
}
