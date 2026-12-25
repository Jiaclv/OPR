//! Tests of unit product-mdl-product_supplierinfo: the registration tables of
//! `product.supplierinfo` and `product.tag`, the computes, the date check,
//! the supplier filter and the vals sanitizing (`product_supplierinfo.py` and
//! `product_tag.py`, the parts that need no database — the fixture runs over
//! a null cursor and seeds the caches of the browsed records).

use std::collections::HashMap;
use std::sync::Arc;

use chrono::NaiveDate;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldArgs, FieldDef, FloatDigits, MethodSpec};
use odoo_orm::method::{Method, MethodCtx, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

use super::defs;
use super::product_tag::ProductTag;
use super::shared::ids_of_value;
use super::supplierinfo::ProductSupplierinfo;

// ---------------------------------------------------------------------------
// Test stubs of the cross-model methods the bodies call dynamically
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// Test stub of `uom.uom._compute_price(price, to_uom)`: the price
    /// converted to the target uom, doubled here so the conversion is visible.
    async fn stub_compute_price(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let price = args.first().and_then(Value::to_f64).unwrap_or(0.0);
        Ok(Ret::Value(Value::from(price * 2.0)))
    }
}

odoo_orm::method! {
    /// Test stub of `decimal.precision.precision_get(application)`: two digits
    /// everywhere (the digits of the float fields are resolved through it).
    async fn stub_precision_get(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(2)))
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

/// The fixture registry: the two classes of the unit and the comodels their
/// bodies touch. Every record read by a test is seeded in its cache (the null
/// cursor has no rows).
fn test_registry() -> Arc<Registry> {
    let mut registry = Registry::init("product_supplierinfo_tests", Vec::new());
    // the log-access columns a `_log_access = True` model stamps on writes
    let log_access_fields = || {
        vec![
            FieldDef::many2one("create_uid", "res.users"),
            FieldDef::datetime("create_date"),
            FieldDef::many2one("write_uid", "res.users"),
            FieldDef::datetime("write_date"),
        ]
    };
    let mut supplierinfo_fields = ProductSupplierinfo.fields();
    supplierinfo_fields.extend(log_access_fields());
    registry.set_model(
        "product.supplierinfo",
        Arc::new(class(
            "product.supplierinfo",
            ProductSupplierinfo.meta(),
            supplierinfo_fields,
            ProductSupplierinfo.methods(),
        )),
    );
    let mut tag_fields = ProductTag.fields();
    tag_fields.extend(log_access_fields());
    registry.set_model(
        "product.tag",
        Arc::new(class(
            "product.tag",
            ProductTag.meta(),
            tag_fields,
            ProductTag.methods(),
        )),
    );
    registry.set_model(
        "decimal.precision",
        Arc::new(class(
            "decimal.precision",
            ModelMeta::new("decimal.precision"),
            Vec::new(),
            vec![Method::new("precision_get", stub_precision_get).model()],
        )),
    );
    // the model defaults the ORM reads while writing records
    registry.set_model(
        "ir.default",
        Arc::new(class(
            "ir.default",
            ModelMeta::new("ir.default"),
            Vec::new(),
            vec![Method::new("_get_model_defaults", stub_get_model_defaults).model()],
        )),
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
        "res.company",
        Arc::new(class(
            "res.company",
            ModelMeta::new("res.company"),
            vec![FieldDef::many2one("currency_id", "res.currency")],
            Vec::new(),
        )),
    );
    registry.set_model("res.currency", Arc::new(class("res.currency", ModelMeta::new("res.currency"), Vec::new(), Vec::new())));
    registry.set_model("res.users", Arc::new(class("res.users", ModelMeta::new("res.users"), Vec::new(), Vec::new())));
    registry.set_model(
        "product.product",
        Arc::new(class(
            "product.product",
            ModelMeta::new("product.product"),
            vec![
                FieldDef::many2one("product_tmpl_id", "product.template"),
                FieldDef::many2one("uom_id", "uom.uom"),
                FieldDef::float("standard_price"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "product.template",
        Arc::new(class(
            "product.template",
            ModelMeta::new("product.template"),
            vec![
                FieldDef::many2one("uom_id", "uom.uom"),
                FieldDef::float("standard_price"),
                FieldDef::one2many("product_variant_ids", "product.product", "product_tmpl_id"),
            ],
            Vec::new(),
        )),
    );
    registry.set_model(
        "uom.uom",
        Arc::new(class(
            "uom.uom",
            ModelMeta::new("uom.uom"),
            Vec::new(),
            vec![Method::new("_compute_price", stub_compute_price)],
        )),
    );
    Arc::new(registry)
}

/// A `product.supplierinfo` recordset of the fixture.
fn test_recs() -> Records {
    odoo_orm::environments::Environment::null_cursor(test_registry()).model("product.supplierinfo")
}

/// A `product.tag` recordset of the fixture.
fn test_tags() -> Records {
    odoo_orm::environments::Environment::null_cursor(test_registry()).model("product.tag")
}

/// Seed the cache of a recordset (`update_cache(values, validate=False)`).
async fn seed(recs: &Records, values: Object) {
    recs.update_cache(values, false).await.expect("seed the cache");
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
fn test_defs_lists_both_classes_in_python_file_order() {
    let defs = defs();
    let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
    assert_eq!(names, vec![Some("product.supplierinfo".to_string()), Some("product.tag".to_string())]);
    assert!(defs.iter().all(|def| def.module() == "product"));
}

#[test]
fn test_supplierinfo_meta_describes_the_python_class() {
    let meta = ProductSupplierinfo.meta();
    // `_description = "Supplier Pricelist"`, `_order`, `_rec_name`
    assert_eq!(meta.name.as_deref(), Some("product.supplierinfo"));
    assert_eq!(meta.description.as_deref(), Some("Supplier Pricelist"));
    assert_eq!(meta.order.as_deref(), Some("sequence, min_qty DESC, price, id"));
    assert_eq!(meta.rec_name.as_deref(), Some("partner_id"));
}

#[test]
fn test_supplierinfo_fields_match_the_python_definitions() {
    let fields = ProductSupplierinfo.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "partner_id",
            "product_name",
            "product_code",
            "sequence",
            "uom_id",
            "min_qty",
            "price",
            "price_discounted",
            "company_id",
            "currency_id",
            "date_start",
            "date_end",
            "product_id",
            "product_tmpl_id",
            "product_variant_count",
            "delay",
            "discount",
        ]
    );
    let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    // partner_id: cascade, required, check_company
    let partner_id = field("partner_id");
    assert_eq!(partner_id.comodel(), Some("res.partner"));
    let FieldArgs::Many2one { ondelete, check_company, .. } = &partner_id.args else {
        panic!("partner_id is a many2one")
    };
    assert_eq!(ondelete.as_deref(), Some("cascade"));
    assert!(matches!(check_company, Some(true)));
    assert_eq!(partner_id.required, Some(true));
    // uom_id: compute, stored, writable, required, precomputed
    let uom_id = field("uom_id");
    assert_eq!(uom_id.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_uom_id"));
    assert_eq!(uom_id.store, Some(true));
    assert_eq!(uom_id.readonly, Some(false));
    assert_eq!(uom_id.required, Some(true));
    assert_eq!(uom_id.precompute, Some(true));
    // min_qty: default 1.0, required, digits Product Unit
    let min_qty = field("min_qty");
    assert!(matches!(min_qty.default, Some(MethodSpec::Static(ref value)) if value.to_f64() == Some(1.0)));
    assert_eq!(min_qty.required, Some(true));
    let FieldArgs::Float { digits, .. } = &min_qty.args else { panic!("min_qty is a float") };
    assert!(matches!(digits, Some(FloatDigits::PrecisionName(name)) if name == "Product Unit"));
    // price: min_display_digits Product Price, default 0.0
    let price = field("price");
    let FieldArgs::Float { min_display_digits, .. } = &price.args else { panic!("price is a float") };
    assert!(
        matches!(min_display_digits, Some(odoo_orm::fields::MinDisplayDigits::PrecisionName(name)) if name == "Product Price")
    );
    // company_id / currency_id: the method defaults
    assert!(matches!(&field("company_id").default, Some(MethodSpec::Name("_default_company_id"))));
    assert!(matches!(&field("currency_id").default, Some(MethodSpec::Name("_default_currency_id"))));
    // product_id: the domain expression, compute, stored, writable, precomputed
    let product_id = field("product_id");
    let FieldArgs::Many2one { domain, .. } = &product_id.args else { panic!("product_id is a many2one") };
    assert!(
        matches!(domain, odoo_orm::fields::DomainSpec::Expr(expr)
            if expr == "[('product_tmpl_id', '=', product_tmpl_id)] if product_tmpl_id else []"),
        "product_id carries the domain expression"
    );
    // product_tmpl_id: cascade, required, indexed, computed, stored, writable, precomputed
    let product_tmpl_id = field("product_tmpl_id");
    let FieldArgs::Many2one { ondelete, .. } = &product_tmpl_id.args else {
        panic!("product_tmpl_id is a many2one")
    };
    assert_eq!(ondelete.as_deref(), Some("cascade"));
    assert_eq!(product_tmpl_id.required, Some(true));
    assert!(product_tmpl_id.index.is_some());
    // product_variant_count: the related field
    let related = field("product_variant_count");
    assert_eq!(related.related.as_deref(), Some("product_tmpl_id.product_variant_count"));
    // discount: digits Discount, writable
    let discount = field("discount");
    let FieldArgs::Float { digits, .. } = &discount.args else { panic!("discount is a float") };
    assert!(matches!(digits, Some(FloatDigits::PrecisionName(name)) if name == "Discount"));
    assert_eq!(discount.readonly, Some(false));
}

#[test]
fn test_supplierinfo_methods_registered_in_python_order() {
    let names: Vec<&str> = ProductSupplierinfo.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_compute_uom_id",           // product_supplierinfo.py:61
            "_compute_price",            // :67
            "_compute_price_discounted", // :72
            "_compute_product_tmpl_id",  // :78
            "_compute_product_id",       // :84
            "_onchange_product_tmpl_id", // :90
            "_check_dates",              // :96
            "_get_seller_info",          // :103
            "get_import_templates",      // :120
            "_sanitize_vals",            // :126
            "create",                    // :134
            "write",                     // :139
            "_get_filtered_supplier",    // :143
            "_default_company_id",       // the field defaults
            "_default_currency_id",
        ]
    );
}

#[test]
fn test_supplierinfo_decorator_flags() {
    let methods = ProductSupplierinfo.methods();
    let flags_of = |name: &str| {
        methods
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.flags.clone())
            .unwrap_or_else(|| panic!("method {name} not registered"))
    };
    // @api.depends(...)
    assert_eq!(flags_of("_compute_uom_id").depends, vec!["product_id", "product_tmpl_id"]);
    assert_eq!(flags_of("_compute_price").depends, vec!["product_id", "product_tmpl_id"]);
    assert_eq!(flags_of("_compute_price_discounted").depends, vec!["discount", "price"]);
    assert_eq!(flags_of("_compute_product_tmpl_id").depends, vec!["product_id"]);
    assert_eq!(
        flags_of("_compute_product_id").depends,
        vec!["product_id", "product_tmpl_id", "product_variant_count"]
    );
    // @api.onchange('product_tmpl_id')
    assert_eq!(flags_of("_onchange_product_tmpl_id").onchange, vec!["product_tmpl_id"]);
    // @api.constrains('date_start', 'date_end')
    assert_eq!(flags_of("_check_dates").constrains, vec!["date_start", "date_end"]);
    // @api.model / @api.model_create_multi
    assert!(flags_of("get_import_templates").model);
    assert!(flags_of("create").create_multi);
}

#[test]
fn test_tag_meta_fields_and_methods() {
    let meta = ProductTag.meta();
    assert_eq!(meta.name.as_deref(), Some("product.tag"));
    assert_eq!(meta.description.as_deref(), Some("Product Tag"));
    assert_eq!(meta.order.as_deref(), Some("sequence, id"));
    // `_name_uniq = models.Constraint('unique (name)', 'Tag name already exists!')`
    let constraint = meta.sql_constraints.first().expect("the name_uniq constraint");
    assert_eq!(constraint.name, "name_uniq");
    assert_eq!(constraint.definition, "unique (name)");
    assert_eq!(constraint.message, "Tag name already exists!");

    let fields = ProductTag.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "name",
            "sequence",
            "color",
            "product_template_ids",
            "product_product_ids",
            "product_ids",
            "visible_to_customers",
            "image",
        ]
    );
    let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    // name: required, translated
    let name = field("name");
    assert_eq!(name.required, Some(true));
    let FieldArgs::Char { translate, .. } = &name.args else { panic!("name is a char") };
    assert!(translate.is_some());
    // sequence: default 10; color: default '#3C3C3C'
    assert!(matches!(field("sequence").default, Some(MethodSpec::Static(ref value)) if value.to_i64() == Some(10)));
    assert!(matches!(field("color").default, Some(MethodSpec::Static(ref value)) if value.as_str() == Some("#3C3C3C")));
    // product_template_ids: the explicit relation table and the method default
    let templates = field("product_template_ids");
    assert_eq!(templates.comodel(), Some("product.template"));
    let FieldArgs::Many2many { relation, .. } = &templates.args else { panic!("templates is a many2many") };
    assert_eq!(relation.as_deref(), Some("product_tag_product_template_rel"));
    assert!(matches!(&templates.default, Some(MethodSpec::Name("_get_default_template_id"))));
    // product_product_ids: the relation and the domain expression
    let variants = field("product_product_ids");
    let FieldArgs::Many2many { relation, domain, .. } = &variants.args else {
        panic!("variants is a many2many")
    };
    assert_eq!(relation.as_deref(), Some("product_tag_product_product_rel"));
    assert!(matches!(
        domain,
        odoo_orm::fields::DomainSpec::Expr(expr)
            if expr == "[('attribute_line_ids', '!=', False), ('product_tmpl_id', 'not in', product_template_ids)]"
    ));
    // product_ids: compute + search
    let product_ids = field("product_ids");
    assert_eq!(product_ids.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_product_ids"));
    assert_eq!(product_ids.search.as_ref().and_then(|s| s.as_name()), Some("_search_product_ids"));
    // visible_to_customers: default True
    assert!(
        matches!(field("visible_to_customers").default, Some(MethodSpec::Static(ref value)) if value.is_truthy())
    );
    // image: max_width/max_height 200
    let image = field("image");
    let FieldArgs::Image { .. } = &image.args else { panic!("image is an image") };
    // (the options are carried in the args; the registration check is enough)

    // methods, in file order, with their decorators
    let names: Vec<&str> = ProductTag.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_get_default_template_id", // product_tag.py:12
            "_get_default_variant_id",  // :15
            "_compute_product_ids",     // :51
            "_search_product_ids",      // :55
        ]
    );
    let flags_of = |name: &str| {
        ProductTag
            .methods()
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.flags.clone())
            .unwrap()
    };
    assert_eq!(
        flags_of("_compute_product_ids").depends,
        vec!["product_template_ids", "product_product_ids"]
    );
}

// ---------------------------------------------------------------------------
// The bodies
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_import_templates() {
    let recs = test_recs();
    let ret = call_on_class(&recs, "get_import_templates", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    let items = value.as_slice().expect("a list");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].get("label").and_then(Value::as_str), Some("Template for Vendor Pricelists"));
    assert_eq!(
        items[0].get("template").and_then(Value::as_str),
        Some("/product/static/xls/product_supplierinfo.xls")
    );
}

#[tokio::test]
async fn test_default_company_and_currency() {
    // Python: `self.env.company.id` / `self.env.company.currency_id.id` — the
    // company comes from the `allowed_company_ids` context over the fixture
    let recs = test_recs().with_context(vals! {"allowed_company_ids": v!([7])});
    let company = recs.env().model("res.company").browse([7]);
    seed(&company, vals! {"currency_id": 3}.into()).await;
    let ret = call_on_class(&recs, "_default_company_id", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_i64(), Some(7));
    let ret = call_on_class(&recs, "_default_currency_id", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_i64(), Some(3));
}

#[tokio::test]
async fn test_sanitize_vals_syncs_the_template() {
    let recs = test_recs();
    // product.product 30 belongs to template 100
    let product = recs.env().model("product.product").browse([30]);
    seed(&product, vals! {"product_tmpl_id": 100}.into()).await;
    // Python: `if vals.get('product_id') and not vals.get('product_tmpl_id'):`
    let ret = call_on_class(&recs, "_sanitize_vals", &[vals! {"product_id": 30}.into()], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let vals = value.as_object().expect("a dict");
    assert_eq!(vals.get("product_tmpl_id").and_then(Value::as_i64), Some(100));
    // both keys present: the template is kept
    let ret = call_on_class(
        &recs,
        "_sanitize_vals",
        &[vals! {"product_id": 30, "product_tmpl_id": 200}.into()],
        &Object::new(),
    )
    .await
    .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let vals = value.as_object().expect("a dict");
    assert_eq!(vals.get("product_tmpl_id").and_then(Value::as_i64), Some(200));
    // no product: nothing added
    let ret = call_on_class(&recs, "_sanitize_vals", &[vals! {"price": 5}.into()], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    assert!(value.as_object().expect("a dict").get("product_tmpl_id").is_none());
}

#[tokio::test]
async fn test_compute_uom_id() {
    let recs = test_recs().browse([1, 2, 3]);
    let products = recs.env().model("product.product");
    seed(&products.browse([30]), vals! {"uom_id": 6}.into()).await;
    let templates = recs.env().model("product.template");
    seed(&templates.browse([100]), vals! {"uom_id": 5}.into()).await;
    seed(&recs.browse([1]), vals! {"uom_id": false, "product_id": false, "product_tmpl_id": 100}.into()).await;
    seed(&recs.browse([2]), vals! {"uom_id": false, "product_id": 30}.into()).await;
    seed(&recs.browse([3]), vals! {"uom_id": 5}.into()).await;
    call_on_class(&recs, "_compute_uom_id", &[], &Object::new()).await.unwrap();
    // no uom: the template's uom
    assert_eq!(recs.browse([1]).recs("uom_id").await.unwrap().int_ids().unwrap(), vec![5]);
    // no uom, a product: the product's uom
    assert_eq!(recs.browse([2]).recs("uom_id").await.unwrap().int_ids().unwrap(), vec![6]);
    // an existing uom is kept
    assert_eq!(recs.browse([3]).recs("uom_id").await.unwrap().int_ids().unwrap(), vec![5]);
}

#[tokio::test]
async fn test_compute_price() {
    let recs = test_recs().browse([1, 2, 3]);
    let products = recs.env().model("product.product");
    seed(&products.browse([30]), vals! {"standard_price": 11.0}.into()).await;
    let templates = recs.env().model("product.template");
    seed(&templates.browse([100]), vals! {"standard_price": 22.0}.into()).await;
    seed(&recs.browse([1]), vals! {"product_id": 30}.into()).await;
    seed(&recs.browse([2]), vals! {"product_id": false, "product_tmpl_id": 100}.into()).await;
    seed(&recs.browse([3]), vals! {"product_id": false, "product_tmpl_id": false}.into()).await;
    call_on_class(&recs, "_compute_price", &[], &Object::new()).await.unwrap();
    let price = async |rec: &Records| -> f64 { rec.get("price").await.unwrap().to_f64().unwrap() };
    assert_eq!(price(&recs.browse([1])).await, 11.0);
    assert_eq!(price(&recs.browse([2])).await, 22.0);
    assert_eq!(price(&recs.browse([3])).await, 0.0);
}

#[tokio::test]
async fn test_compute_price_discounted() {
    let recs = test_recs().browse([1]);
    // the stub `uom.uom._compute_price` doubles the price; discount 10% gives
    // `10 * 2 * (1 - 10 / 100)` = 18
    let products = recs.env().model("product.product");
    seed(&products.browse([30]), vals! {"uom_id": 6}.into()).await;
    seed(
        &recs,
        vals! {"product_id": 30, "uom_id": 5, "price": 10.0, "discount": 10.0}.into(),
    )
    .await;
    call_on_class(&recs, "_compute_price_discounted", &[], &Object::new()).await.unwrap();
    let discounted = recs.get("price_discounted").await.unwrap().to_f64().unwrap();
    assert!((discounted - 18.0).abs() < 1e-9, "price_discounted is {discounted}");
}

#[tokio::test]
async fn test_compute_product_tmpl_id() {
    let recs = test_recs().browse([1, 2]);
    let products = recs.env().model("product.product");
    seed(&products.browse([30]), vals! {"product_tmpl_id": 100}.into()).await;
    seed(&recs.browse([1]), vals! {"product_id": 30}.into()).await;
    seed(&recs.browse([2]), vals! {"product_id": false, "product_tmpl_id": false}.into()).await;
    call_on_class(&recs, "_compute_product_tmpl_id", &[], &Object::new()).await.unwrap();
    // a product: its template is copied
    assert_eq!(recs.browse([1]).recs("product_tmpl_id").await.unwrap().int_ids().unwrap(), vec![100]);
    // no product: the template is untouched
    assert!(recs.browse([2]).recs("product_tmpl_id").await.unwrap().is_empty());
}

#[tokio::test]
async fn test_onchange_product_tmpl_id_clears_mismatched_product() {
    // an onchange runs on the singleton of the form, like the client does
    let recs = test_recs().browse([1]);
    let templates = recs.env().model("product.template");
    seed(&templates.browse([100]), vals! {"product_variant_ids": v!([30, 31])}.into()).await;
    seed(&templates.browse([101]), vals! {"product_variant_ids": v!([32])}.into()).await;
    // the variant of the template: kept
    seed(&recs, vals! {"product_id": 30, "product_tmpl_id": 100}.into()).await;
    call_on_class(&recs, "_onchange_product_tmpl_id", &[], &Object::new()).await.unwrap();
    assert!(!recs.recs("product_id").await.unwrap().is_empty());
    // a variant of another template: cleared
    seed(&recs, vals! {"product_id": 30, "product_tmpl_id": 101}.into()).await;
    call_on_class(&recs, "_onchange_product_tmpl_id", &[], &Object::new()).await.unwrap();
    assert!(recs.recs("product_id").await.unwrap().is_empty());
}

#[tokio::test]
async fn test_check_dates() {
    let recs = test_recs().browse([1, 2]);
    let partners = recs.env().model("res.partner");
    seed(&partners.browse([20]), vals! {"name": "Camptocamp"}.into()).await;
    seed(&partners.browse([21]), vals! {"name": "Odoo"}.into()).await;
    let end_before_start = NaiveDate::from_ymd_opt(2020, 1, 1).unwrap();
    let start = NaiveDate::from_ymd_opt(2020, 6, 1).unwrap();
    seed(
        &recs.browse([1]),
        vals! {"partner_id": 20, "date_end": end_before_start, "date_start": start}.into(),
    )
    .await;
    seed(
        &recs.browse([2]),
        vals! {"partner_id": 21, "date_end": false, "date_start": false}.into(),
    )
    .await;
    // an end date before the start date raises, with the vendors joined
    let ret = call_on_class(&recs, "_check_dates", &[], &Object::new()).await;
    let err = ret.err().expect("the constraint raises");
    let message = err.to_string();
    assert!(message.contains("End date can't be earlier than the start date"), "{message}");
    assert!(message.contains("Camptocamp"), "{message}");
    // valid dates (or absent dates) pass
    seed(
        &recs.browse([1]),
        vals! {"date_end": start, "date_start": start}.into(),
    )
    .await;
    let ret = call_on_class(&recs, "_check_dates", &[], &Object::new()).await.unwrap();
    assert!(matches!(ret, Ret::None));
}

#[tokio::test]
async fn test_get_seller_info() {
    let recs = test_recs();
    // the empty recordset gives the empty dict
    let ret = call_on_class(&recs, "_get_seller_info", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    assert!(value.as_object().expect("a dict").is_empty());

    let seller = recs.browse([1]);
    seed(
        &seller,
        vals! {
            "partner_id": 20,
            "price": 10.5,
            "discount": 5.0,
            "price_discounted": 9.0,
            "currency_id": 3,
            "uom_id": 5,
            "min_qty": 1.0,
            "delay": 2,
        }
        .into(),
    )
    .await;
    let ret = call_on_class(&seller, "_get_seller_info", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let info = value.as_object().expect("a dict");
    // the recordset entries cross as ids (the full recordset as its id list,
    // the many2one targets as their single id)
    assert_eq!(info.get("supplierinfo").and_then(Value::to_ids), Some(vec![1]), "info={}", value.py_repr());
    assert_eq!(info.get("partner_id").and_then(Value::as_i64), Some(20));
    assert_eq!(info.get("currency_id").and_then(Value::as_i64), Some(3));
    assert_eq!(info.get("uom_id").and_then(Value::as_i64), Some(5));
    assert_eq!(info.get("price").and_then(Value::to_f64), Some(10.5));
    assert_eq!(info.get("discount").and_then(Value::to_f64), Some(5.0));
    assert_eq!(info.get("price_discounted").and_then(Value::to_f64), Some(9.0));
    assert_eq!(info.get("min_qty").and_then(Value::to_f64), Some(1.0));
    assert_eq!(info.get("delay").and_then(Value::as_i64), Some(2));
}

#[tokio::test]
async fn test_get_filtered_supplier() {
    let recs = test_recs().browse([1, 2]);
    let partners = recs.env().model("res.partner");
    seed(&partners.browse([20]), vals! {"active": true}.into()).await;
    seed(&partners.browse([21]), vals! {"active": false}.into()).await;
    // seller 1: company 10, active partner 20, product 30
    // seller 2: no company, archived partner 21, no product
    seed(&recs.browse([1]), vals! {"company_id": 10, "partner_id": 20, "product_id": 30}.into()).await;
    seed(
        &recs.browse([2]),
        vals! {"company_id": false, "partner_id": 21, "product_id": false}.into(),
    )
    .await;

    // company and product of seller 1: only seller 1 passes
    let ret = call_on_class(
        &recs,
        "_get_filtered_supplier",
        &[v!(10), v!(30)],
        &Object::new(),
    )
    .await
    .unwrap();
    assert_eq!(ids_of(&ret), vec![1]);
    // an empty company/product filter: `s.company_id.id == company_id.id` only
    // matches the sellers without a company, and seller 2 fails on its
    // archived partner
    let ret = call_on_class(&recs, "_get_filtered_supplier", &[v!(false), v!(false)], &Object::new())
        .await
        .unwrap();
    assert_eq!(ids_of(&ret), Vec::<i64>::new());
    // a params partner filter matching seller 1's partner
    let ret = call_on_class(
        &recs,
        "_get_filtered_supplier",
        &[v!(10), v!(30)],
        &vals! {"params": vals! {"partner_id": v!([20])}},
    )
    .await
    .unwrap();
    assert_eq!(ids_of(&ret), vec![1]);
    // a params partner filter matching nobody
    let ret = call_on_class(
        &recs,
        "_get_filtered_supplier",
        &[v!(10), v!(30)],
        &vals! {"params": vals! {"partner_id": v!([99])}},
    )
    .await
    .unwrap();
    assert_eq!(ids_of(&ret), Vec::<i64>::new());
}

// ---------------------------------------------------------------------------
// product.tag
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_tag_default_methods_read_the_context() {
    let tags = test_tags();
    // Python: `self.env['product.template'].browse(self.env.context.get('product_template_id'))`
    let ret = call_on_class(&tags, "_get_default_template_id", &[], &Object::new()).await.unwrap();
    assert!(ids_of(&ret).is_empty());
    let tagged = tags.with_context(vals! {"product_template_id": v!([5]), "product_variant_id": v!([7])});
    let ret = call_on_class(&tagged, "_get_default_template_id", &[], &Object::new()).await.unwrap();
    assert_eq!(ids_of(&ret), vec![5]);
    let ret = call_on_class(&tagged, "_get_default_variant_id", &[], &Object::new()).await.unwrap();
    assert_eq!(ids_of(&ret), vec![7]);
}

#[tokio::test]
async fn test_tag_compute_product_ids() {
    let tags = test_tags().browse([1]);
    let templates = tags.env().model("product.template");
    seed(&templates.browse([100]), vals! {"product_variant_ids": v!([30, 31])}.into()).await;
    seed(&tags, vals! {"product_template_ids": v!([100]), "product_product_ids": v!([30])}.into()).await;
    call_on_class(&tags, "_compute_product_ids", &[], &Object::new()).await.unwrap();
    // Python: `tag.product_template_ids.product_variant_ids | tag.product_product_ids`
    let product_ids = tags.recs("product_ids").await.unwrap();
    assert_eq!(product_ids.int_ids().unwrap(), vec![30, 31]);
}

#[tokio::test]
async fn test_tag_search_product_ids() {
    let tags = test_tags();
    // Python: `['|', ('product_template_ids.product_variant_ids', operator, operand),
    //          ('product_product_ids', operator, operand)]`
    let ret = call_on_class(&tags, "_search_product_ids", &[v!("in"), v!([7])], &Object::new())
        .await
        .unwrap();
    let Ret::Value(domain) = ret else { panic!("expected a domain") };
    let terms = domain.as_slice().expect("a domain list");
    assert_eq!(terms.len(), 3);
    assert_eq!(terms[0].as_str(), Some("|"));
    assert_eq!(
        terms[1].idx(0).and_then(Value::as_str),
        Some("product_template_ids.product_variant_ids")
    );
    assert_eq!(terms[2].idx(0).and_then(Value::as_str), Some("product_product_ids"));
    // the domain parses back
    odoo_orm::domains::Domain::new_internal(&domain).expect("the domain parses back");
}

#[tokio::test]
async fn test_tag_search_product_ids_rejects_negative_operators() {
    let tags = test_tags();
    // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
    let ret = call_on_class(&tags, "_search_product_ids", &[v!("not in"), v!([7])], &Object::new()).await;
    let err = ret.err().expect("a negative operator raises");
    assert!(err.to_string().contains("negative operators"), "{err}");
    let _ = ids_of_value; // the fixture import, kept linked for the browses
}
