//! Tests of unit product-rep-product_label_report: the registration tables of
//! the five report models, the label preparation / pagination (pure dict
//! logic), the three `_get_report_values` entry points and the pricelist
//! report data (`product_label_report.py` and `product_pricelist_report.py`,
//! the parts that need no database — the fixture runs over a null cursor and
//! seeds the caches of the browsed records).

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
use super::label_report::{ReportLabelBase, ReportLabelDymo, ReportLabelPdf, ReportLabelZpl};
use super::pricelist_report::ProductPricelistReport;

// ---------------------------------------------------------------------------
// Test stubs of the cross-model methods the bodies call dynamically
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// Test stub of `res.users._is_internal`: the `test_is_internal` context
    /// key (default `false`, like a portal user).
    async fn stub_is_internal(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(
            recs.env().context().get("test_is_internal").cloned().unwrap_or_else(|| v!(false)),
        ))
    }
}

odoo_orm::method! {
    /// Test stub of `res.users._get_company_ids`: the companies of the test
    /// user (the `test_company_ids` context key, default the allowed ones).
    async fn stub_get_company_ids(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(
            recs
                .env()
                .context()
                .get("test_company_ids")
                .cloned()
                .or_else(|| recs.env().context().get("allowed_company_ids").cloned())
                .unwrap_or_else(|| v!([1, 7])),
        ))
    }
}

odoo_orm::method! {
    /// Test stub of `res.users._get_group_ids`: the group `base.group_user`
    /// (the internal-user group of the test).
    async fn stub_get_group_ids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!([1])))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.access._get_all_access()`: a read permission for
    /// every fixture model (the `{model: [[id, group_id, operation, domain]]}`
    /// wire shape, a global rule with the empty — true — domain).
    async fn stub_get_all_access(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut by_model = Object::new();
        for model in [
            "report.product.report_pricelist",
            "product.pricelist",
            "product.product",
            "product.template",
            "product.category",
            "uom.uom",
            "res.currency",
            "res.company",
            "res.users",
            "res.partner",
        ] {
            // `[id, group_id=1, "crud", domain=[]]` — a permission of the group
            // the stub user has (a falsy group would be a restriction); the
            // operation field carries the ir.access code, not the ORM operation
            by_model.insert(model.to_string(), v!([v!([1, 1, v!("crud"), v!([])])]));
        }
        Ok(Ret::Value(Value::Object(by_model)))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.access._eval_context()`: an empty eval context.
    async fn stub_eval_context(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!({})))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.access._make_model_access_error(...)`: the error
    /// message the Python raises as `AccessError`.
    async fn stub_make_model_access_error(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let model = args.first().and_then(Value::as_str).unwrap_or("?");
        let operation = args.get(1).and_then(Value::as_str).unwrap_or("?");
        Ok(Ret::Value(Value::from(format!(
            "Sorry, you are not allowed to access this document ({operation} on {model})."
        ))))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.access._make_record_access_error(...)`: the error
    /// message the Python raises as `AccessError`.
    async fn stub_make_record_access_error(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let model = args.first().and_then(Value::as_str).unwrap_or("?");
        let operation = args.get(2).and_then(Value::as_str).unwrap_or("?");
        Ok(Ret::Value(Value::from(format!(
            "Sorry, you are not allowed to access this document ({operation} on {model})."
        ))))
    }
}

odoo_orm::method! {
    /// Test stub of `product.pricelist._get_product_price(product, quantity,
    /// uom=..., date=...)`: ten times the quantity.
    async fn stub_get_product_price(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let quantity = args.get(1).and_then(Value::to_f64).unwrap_or(0.0);
        Ok(Ret::Value(Value::from(quantity * 10.0)))
    }
}

odoo_orm::method! {
    /// Test stub of `product.pricelist._get_related_uoms(product)`: no uom.
    async fn stub_get_related_uoms(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(Value::Bool(false)))
    }
}

odoo_orm::method! {
    /// Test stub of `product._has_multiple_uoms()`: the `test_multiple_uoms`
    /// context key (default `false`).
    async fn stub_has_multiple_uoms(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(
            recs.env().context().get("test_multiple_uoms").cloned().unwrap_or_else(|| v!(false)),
        ))
    }
}

odoo_orm::method! {
    /// Test stub of `ir.qweb._render(template, values)`: the rendered page of
    /// the test, naming the template.
    async fn stub_qweb_render(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let template = args.first().and_then(Value::as_str).unwrap_or("");
        Ok(Ret::Value(Value::from(format!("<html>{template}</html>"))))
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

/// The fixture registry: the five report models (the three concrete label
/// reports also carry the inherited base methods, so the `self._prepare_*`
/// calls of the Python resolve through the same class) and the comodels.
fn test_registry() -> Arc<Registry> {
    let mut registry = Registry::init("product_label_report_tests", Vec::new());
    let base_methods = ReportLabelBase.methods();

    let mut base_all = base_methods.clone();
    base_all.extend(ReportLabelBase.methods());
    registry.set_model(
        "report.product.label.base",
        Arc::new(class(
            "report.product.label.base",
            ReportLabelBase.meta(),
            Vec::new(),
            base_methods.clone(),
        )),
    );
    let mut pdf_methods = base_methods.clone();
    pdf_methods.extend(ReportLabelPdf.methods());
    registry.set_model(
        "report.product.report_product_label_pdf",
        Arc::new(class(
            "report.product.report_product_label_pdf",
            ReportLabelPdf.meta(),
            Vec::new(),
            pdf_methods,
        )),
    );
    let mut dymo_methods = base_methods.clone();
    dymo_methods.extend(ReportLabelDymo.methods());
    registry.set_model(
        "report.product.report_product_label_dymo",
        Arc::new(class(
            "report.product.report_product_label_dymo",
            ReportLabelDymo.meta(),
            Vec::new(),
            dymo_methods,
        )),
    );
    let mut zpl_methods = base_methods.clone();
    zpl_methods.extend(ReportLabelZpl.methods());
    registry.set_model(
        "report.product.report_product_label_zpl",
        Arc::new(class(
            "report.product.report_product_label_zpl",
            ReportLabelZpl.meta(),
            Vec::new(),
            zpl_methods,
        )),
    );
    registry.set_model(
        "report.product.report_pricelist",
        Arc::new(class(
            "report.product.report_pricelist",
            ProductPricelistReport.meta(),
            Vec::new(),
            ProductPricelistReport.methods(),
        )),
    );
    registry.set_model(
        "res.users",
        Arc::new(class(
            "res.users",
            ModelMeta::new("res.users"),
            vec![FieldDef::many2one("company_id", "res.company")],
            vec![
                Method::new("_is_internal", stub_is_internal),
                Method::new("_get_company_ids", stub_get_company_ids),
                Method::new("_get_group_ids", stub_get_group_ids),
            ],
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
    registry.set_model(
        "res.currency",
        Arc::new(class(
            "res.currency",
            ModelMeta::new("res.currency"),
            vec![FieldDef::char("name")],
            Vec::new(),
        )),
    );
    // the access rules are consulted on the non-superuser reads; over the
    // null cursor none applies
    registry.set_model(
        "ir.access",
        Arc::new(class(
            "ir.access",
            ModelMeta::new("ir.access"),
            Vec::new(),
            vec![
                Method::new("_get_all_access", stub_get_all_access),
                Method::new("_eval_context", stub_eval_context),
                Method::new("_make_model_access_error", stub_make_model_access_error),
                Method::new("_make_record_access_error", stub_make_record_access_error),
            ],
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
        "decimal.precision",
        Arc::new(class("decimal.precision", ModelMeta::new("decimal.precision"), Vec::new(), Vec::new())),
    );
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
        "ir.qweb",
        Arc::new(class("ir.qweb", ModelMeta::new("ir.qweb"), Vec::new(), vec![Method::new("_render", stub_qweb_render)])),
    );
    registry.set_model(
        "product.pricelist",
        Arc::new(class(
            "product.pricelist",
            ModelMeta::new("product.pricelist"),
            vec![FieldDef::many2one("currency_id", "res.currency")],
            vec![
                Method::new("_get_product_price", stub_get_product_price),
                Method::new("_get_related_uoms", stub_get_related_uoms),
            ],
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
                FieldDef::char("default_code"),
                FieldDef::char("barcode"),
                FieldDef::integer("product_variant_count"),
                FieldDef::many2one("uom_id", "uom.uom"),
                FieldDef::many2one("categ_id", "product.category"),
                FieldDef::one2many("product_variant_ids", "product.product", "product_tmpl_id"),
            ],
            vec![Method::new("_has_multiple_uoms", stub_has_multiple_uoms)],
        )),
    );
    registry.set_model(
        "product.template",
        Arc::new(class(
            "product.template",
            ModelMeta::new("product.template"),
            vec![
                FieldDef::char("name"),
                FieldDef::char("display_name"),
                FieldDef::char("default_code"),
                FieldDef::char("barcode"),
                FieldDef::integer("product_variant_count"),
                FieldDef::many2one("uom_id", "uom.uom"),
                FieldDef::many2one("categ_id", "product.category"),
                FieldDef::one2many("product_variant_ids", "product.product", "product_tmpl_id"),
            ],
            vec![Method::new("_has_multiple_uoms", stub_has_multiple_uoms)],
        )),
    );
    registry.set_model(
        "product.category",
        Arc::new(class(
            "product.category",
            ModelMeta::new("product.category"),
            vec![FieldDef::char("name")],
            Vec::new(),
        )),
    );
    registry.set_model(
        "uom.uom",
        Arc::new(class(
            "uom.uom",
            ModelMeta::new("uom.uom"),
            vec![FieldDef::char("name")],
            Vec::new(),
        )),
    );
    Arc::new(registry)
}

/// A `report.product.label.base` recordset of the fixture.
fn test_label_report() -> Records {
    odoo_orm::environments::Environment::null_cursor(test_registry()).model("report.product.label.base")
}

/// A `report.product.report_pricelist` recordset of the fixture.
fn test_pricelist_report() -> Records {
    odoo_orm::environments::Environment::null_cursor(test_registry()).model("report.product.report_pricelist")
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

// ---------------------------------------------------------------------------
// The registration tables
// ---------------------------------------------------------------------------

#[test]
fn test_defs_lists_the_five_report_models_in_python_file_order() {
    let defs = defs();
    let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
    assert_eq!(
        names,
        vec![
            Some("report.product.label.base".to_string()),
            Some("report.product.report_product_label_pdf".to_string()),
            Some("report.product.report_product_label_dymo".to_string()),
            Some("report.product.report_product_label_zpl".to_string()),
            Some("report.product.report_pricelist".to_string()),
        ]
    );
    // all abstract models of the `product` addon
    assert!(defs.iter().all(|def| def.meta().abstract_));
    assert!(defs.iter().all(|def| def.module() == "product"));
    // the three concrete label reports inherit from the base
    for def in &defs[1..4] {
        assert_eq!(def.meta().inherit, vec!["report.product.label.base".to_string()]);
    }
}

#[test]
fn test_label_base_tables() {
    let meta = ReportLabelBase.meta();
    assert_eq!(meta.name.as_deref(), Some("report.product.label.base"));
    assert_eq!(meta.description.as_deref(), Some("Base Label Report"));
    assert!(meta.abstract_);
    let names: Vec<&str> = ReportLabelBase.methods().iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_prepare_invisible_label",   // product_label_report.py:27
            "_prepare_rendering_labels",  // :30
            "_expand_labels",             // :42
            "_prepare_report_values",     // :49
            "_organize_labels",           // :55
            "_get_report_label_values",   // :71
        ]
    );
    // the pdf / dymo / zpl reports register `_get_report_values` only
    for (report, expected) in [
        (ReportLabelPdf.meta(), "report.product.report_product_label_pdf"),
        (ReportLabelDymo.meta(), "report.product.report_product_label_dymo"),
        (ReportLabelZpl.meta(), "report.product.report_product_label_zpl"),
    ] {
        assert_eq!(expected, report.name.as_deref().unwrap_or(""));
    }
    for methods in [
        ReportLabelPdf.methods(),
        ReportLabelDymo.methods(),
        ReportLabelZpl.methods(),
    ] {
        assert_eq!(methods.iter().map(|m| m.name).collect::<Vec<_>>(), vec!["_get_report_values"]);
    }
}

#[test]
fn test_pricelist_report_tables() {
    let meta = ProductPricelistReport.meta();
    assert_eq!(meta.name.as_deref(), Some("report.product.report_pricelist"));
    assert_eq!(meta.description.as_deref(), Some("Pricelist Report"));
    assert!(meta.abstract_);
    let methods = ProductPricelistReport.methods();
    assert_eq!(
        methods.iter().map(|m| m.name).collect::<Vec<_>>(),
        vec!["_get_report_values", "get_html", "_get_report_data", "_get_product_data"]
    );
    // `@api.readonly @api.model` on get_html
    let get_html = methods.iter().find(|m| m.name == "get_html").unwrap();
    assert!(get_html.flags.model);
    assert!(get_html.flags.readonly);
}

// ---------------------------------------------------------------------------
// The label preparation and pagination (product_label_report.py)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_prepare_invisible_label() {
    let recs = test_label_report();
    let ret = call_on_class(&recs, "_prepare_invisible_label", &[], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let label = value.as_object().expect("a dict");
    assert_eq!(label.len(), 1);
    assert!(label.get("invisible").cloned().unwrap_or(v!(false)).is_truthy());
}

#[tokio::test]
async fn test_prepare_rendering_labels_merges_the_defaults() {
    let recs = test_label_report();
    // Python: `rendering_label = {**self._label_defaults, **label, 'invisible': False}`
    let labels = v!([v!({"name": "Desk", "copies": 2, "extra_content": "<b>hi</b>"})]);
    let ret = call_on_class(&recs, "_prepare_rendering_labels", &[labels], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a list") };
    let items = value.as_slice().expect("the labels");
    assert_eq!(items.len(), 1);
    let label = items[0].as_object().expect("a label dict");
    // the defaults filled in
    assert_eq!(label.get("barcode_type").and_then(Value::as_str), Some("barcode"));
    assert_eq!(label.get("barcode_value").and_then(Value::as_str), Some(""));
    assert_eq!(label.get("secondary_text").and_then(Value::as_str), Some(""));
    // the given values won
    assert_eq!(label.get("name").and_then(Value::as_str), Some("Desk"));
    assert_eq!(label.get("copies").and_then(Value::as_i64), Some(2));
    // visible, and the extra content sanitized (it passes through)
    assert!(!label.get("invisible").cloned().unwrap_or(v!(true)).is_truthy());
    assert_eq!(label.get("extra_content").and_then(Value::as_str), Some("<b>hi</b>"));
}

#[tokio::test]
async fn test_prepare_rendering_labels_sanitizes_the_extra_content() {
    let recs = test_label_report();
    // Python: `rendering_label['extra_content'] = html_sanitize(label.get('extra_content') or '')`
    let labels = v!([v!({"extra_content": "<p onclick=\"evil()\">ok</p><script>bad()</script>"})]);
    let ret = call_on_class(&recs, "_prepare_rendering_labels", &[labels], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a list") };
    let label = value.as_slice().expect("the labels")[0].as_object().expect("a dict");
    let extra = label.get("extra_content").and_then(Value::as_str).unwrap_or("");
    assert!(extra.contains("ok"), "{extra}");
    assert!(!extra.contains("script"), "{extra}");
    assert!(!extra.contains("onclick"), "{extra}");
    // the falsy extra content gives the empty string
    let labels = v!([v!({})]);
    let ret = call_on_class(&recs, "_prepare_rendering_labels", &[labels], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a list") };
    let label = value.as_slice().expect("the labels")[0].as_object().expect("a dict");
    assert_eq!(label.get("extra_content").and_then(Value::as_str), Some(""));
}

#[tokio::test]
async fn test_expand_labels_repeats_by_copies() {
    let recs = test_label_report();
    // Python: `[dict(label) for label in labels for _copy in range(label['copies'])]`
    let labels = v!([v!({"name": "A", "copies": 3}), v!({"name": "B", "copies": 1})]);
    let ret = call_on_class(&recs, "_expand_labels", &[labels], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a list") };
    let items = value.as_slice().expect("the labels");
    assert_eq!(items.len(), 4);
    let names: Vec<&str> = items.iter().map(|l| l.get("name").and_then(Value::as_str).unwrap_or("")).collect();
    assert_eq!(names, vec!["A", "A", "A", "B"]);
}

#[tokio::test]
async fn test_prepare_report_values() {
    let recs = test_label_report();
    // Python: `{'labels': self._expand_labels(self._prepare_rendering_labels(data['labels'])),
    //          'label_template': data['label_template']}`
    let data = v!({
        "labels": v!([v!({"name": "A", "copies": 2})]),
        "label_template": "product.barcode_2x7_label",
    });
    let ret = call_on_class(&recs, "_prepare_report_values", &[data], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let values = value.as_object().expect("a dict");
    let labels = values.get("labels").and_then(Value::as_slice).expect("the labels");
    assert_eq!(labels.len(), 2);
    assert_eq!(labels[0].get("name").and_then(Value::as_str), Some("A"));
    assert_eq!(values.get("label_template").and_then(Value::as_str), Some("product.barcode_2x7_label"));
}

#[tokio::test]
async fn test_organize_labels_paginates_and_pads() {
    let recs = test_label_report();
    // Python: `if not labels: return []`
    let ret = call_on_class(&recs, "_organize_labels", &[v!([]), v!(2), v!(2)], &Object::new())
        .await
        .unwrap();
    let Ret::Value(pages) = ret else { panic!("expected a list") };
    assert!(pages.as_slice().expect("the pages").is_empty());

    // three labels in a 2x7 layout: one page of 7 rows, padded with invisible
    // labels, the three real ones first
    let labels = v!([v!({"name": "A", "invisible": false}), v!({"name": "B", "invisible": false}), v!({"name": "C", "invisible": false})]);
    let ret = call_on_class(&recs, "_organize_labels", &[labels, v!(7), v!(2)], &Object::new())
        .await
        .unwrap();
    let Ret::Value(pages) = ret else { panic!("expected a list") };
    let page_list = pages.as_slice().expect("the pages");
    assert_eq!(page_list.len(), 1);
    let rows = page_list[0].as_slice().expect("the rows");
    assert_eq!(rows.len(), 7);
    let first_row = rows[0].as_slice().expect("a row");
    assert_eq!(first_row.len(), 2);
    assert_eq!(first_row[0].get("name").and_then(Value::as_str), Some("A"));
    assert_eq!(first_row[1].get("name").and_then(Value::as_str), Some("B"));
    // the padding is invisible and unnamed
    let last_row = rows[6].as_slice().expect("a row");
    assert!(last_row[1].get("invisible").cloned().unwrap_or(v!(false)).is_truthy());

    // rows=1, columns=1: one page per label
    let labels = v!([v!({"name": "A"}), v!({"name": "B"})]);
    let ret = call_on_class(&recs, "_organize_labels", &[labels, v!(1), v!(1)], &Object::new())
        .await
        .unwrap();
    let Ret::Value(pages) = ret else { panic!("expected a list") };
    let page_list = pages.as_slice().expect("the pages");
    assert_eq!(page_list.len(), 2);
}

#[tokio::test]
async fn test_get_report_label_values() {
    let recs = test_label_report();
    // Python: `{'label_pages': label_pages, 'page_numbers': len(label_pages)}`
    let labels = v!([v!({"name": "A"}), v!({"name": "B"}), v!({"name": "C"})]);
    let ret = call_on_class(&recs, "_get_report_label_values", &[labels, v!(2), v!(2)], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let values = value.as_object().expect("a dict");
    let pages = values.get("label_pages").and_then(Value::as_slice).expect("the pages");
    assert_eq!(pages.len(), 1);
    assert_eq!(values.get("page_numbers").and_then(Value::as_i64), Some(1));
    // two labels per page: 3 labels need 2 pages
    let labels = v!([v!({"name": "A"}), v!({"name": "B"}), v!({"name": "C"})]);
    let ret = call_on_class(&recs, "_get_report_label_values", &[labels, v!(1), v!(2)], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let values = value.as_object().expect("a dict");
    assert_eq!(values.get("page_numbers").and_then(Value::as_i64), Some(2));
}

#[tokio::test]
async fn test_get_report_values_pdf_paginates() {
    let recs = test_label_report().env().model("report.product.report_product_label_pdf");
    // Python: `layout = data['layout']; report_values = self._prepare_report_values(data)
    //          labels = report_values.pop('labels')
    //          report_values.update(self._get_report_label_values(labels, ...))`
    let data = v!({
        "labels": v!([v!({"name": "A", "copies": 2})]),
        "label_template": "product.barcode_2x7_label",
        "layout": v!({"rows": 2, "columns": 2}),
    });
    let ret = call_on_class(&recs, "_get_report_values", &[v!([]), data], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let values = value.as_object().expect("a dict");
    // the labels are gone, replaced by the pages
    assert!(values.get("labels").is_none());
    let pages = values.get("label_pages").and_then(Value::as_slice).expect("the pages");
    assert_eq!(pages.len(), 1);
    assert_eq!(values.get("page_numbers").and_then(Value::as_i64), Some(1));
    assert_eq!(values.get("label_template").and_then(Value::as_str), Some("product.barcode_2x7_label"));
}

#[tokio::test]
async fn test_get_report_values_dymo_counts_the_labels() {
    let recs = test_label_report().env().model("report.product.report_product_label_dymo");
    // Python: `report_values['page_numbers'] = len(report_values['labels'])`
    let data = v!({
        "labels": v!([v!({"name": "A"}), v!({"name": "B"}), v!({"name": "C"})]),
        "label_template": "product.barcode_dymo_label",
    });
    let ret = call_on_class(&recs, "_get_report_values", &[v!([]), data], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let values = value.as_object().expect("a dict");
    assert_eq!(values.get("page_numbers").and_then(Value::as_i64), Some(3));
    assert_eq!(values.get("labels").and_then(Value::as_slice).map(<[Value]>::len), Some(3));
}

#[tokio::test]
async fn test_get_report_values_zpl_encodes_the_strings() {
    let recs = test_label_report().env().model("report.product.report_product_label_zpl");
    // Python: `label[key] = value.translate(ZPL_TRANSLATE)` for every string
    // but `barcode_type`
    let data = v!({
        "labels": v!([v!({
            "barcode_type": "barcode",
            "name": "A_B^C<D>E&F\"G'H~I",
            "copies": 1,
        })]),
        "label_template": "product.barcode_zpl_label",
    });
    let ret = call_on_class(&recs, "_get_report_values", &[v!([]), data], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let values = value.as_object().expect("a dict");
    let labels = values.get("labels").and_then(Value::as_slice).expect("the labels");
    let label = labels[0].as_object().expect("a label");
    // `_5F` `_5E` `_7E` `_3C` `_3E` `_26` `_22` `_27` — the ^FH escapes
    assert_eq!(
        label.get("name").and_then(Value::as_str),
        Some("A_5FB_5EC_3CD_3EE_26F_22G_27H_7EI")
    );
    // the barcode_type is not translated, the non-strings untouched
    assert_eq!(label.get("barcode_type").and_then(Value::as_str), Some("barcode"));
    assert_eq!(label.get("copies").and_then(Value::as_i64), Some(1));
}

// ---------------------------------------------------------------------------
// The pricelist report (product_pricelist_report.py)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_pricelist_report_denies_the_portal_users() {
    // Python: `if not (self.env.su or self.env.user._is_internal()):
    //          raise AccessError(...)` — a non-superuser environment over a
    // null cursor (a `detached` cursor is closed and refuses every statement)
    let registry = test_registry();
    let env = odoo_orm::environments::Environment::new(
        odoo::sql_db::Cursor::null("product_label_report_tests"),
        2,
        Object::new(),
        false,
        registry,
    )
    .expect("the null-cursor environment");
    // the user and its company (the currency fallback after the check)
    let user = env.model("res.users").browse([2]);
    seed(&user, vals! {"company_id": 7}.into()).await;
    let company = env.model("res.company").browse([7]);
    seed(&company, vals! {"currency_id": 1}.into()).await;
    let recs = env.model("report.product.report_pricelist");
    let ret = call_on_class(&recs, "_get_report_data", &[v!({}), v!("html")], &Object::new()).await;
    let err = ret.err().expect("a non-internal user is denied");
    assert!(err.to_string().contains("Sorry, you are not allowed to access this document."), "{err}");
    // an internal user passes the check
    let internal = recs.with_context(vals! {"test_is_internal": true, "allowed_company_ids": v!([7])});
    let ret = call_on_class(&internal, "_get_report_data", &[v!({}), v!("html")], &Object::new()).await;
    assert!(ret.is_ok(), "an internal user is allowed: {ret:?}");
}

#[tokio::test]
async fn test_pricelist_report_data_without_records() {
    let recs = test_pricelist_report();
    // the superuser's company for the currency fallback
    let user = recs.env().model("res.users").browse([1]);
    seed(&user, vals! {"company_id": 7}.into()).await;
    let company = recs.env().model("res.company").browse([7]);
    seed(&company, vals! {"currency_id": 1}.into()).await;
    // no pricelist in the data and none in the (empty) database: the falsy
    // pricelist; no active ids: no product rows
    let ret = call_on_class(&recs, "_get_report_data", &[v!({}), v!("html")], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let values = value.as_object().expect("a dict");
    assert!(values.get("is_html_type").cloned().unwrap_or(v!(false)).is_truthy());
    assert!(values.get("is_product_tmpl").cloned().unwrap_or(v!(false)).is_truthy());
    assert!(!values.get("display_pricelist_title").cloned().unwrap_or(v!(true)).is_truthy());
    // the falsy pricelist crosses as False
    assert!(!values.get("pricelist").cloned().unwrap_or(v!(true)).is_truthy());
    assert!(values.get("products").and_then(Value::as_slice).expect("the products").is_empty());
    assert_eq!(values.get("quantities").and_then(Value::as_slice).map(<[Value]>::len), Some(1));
    // the date defaults to the context today
    assert!(values.get("date").cloned().unwrap_or(Value::Null).as_date().is_some());
}

#[tokio::test]
async fn test_pricelist_report_data_of_products() {
    let recs = test_pricelist_report();
    let product = recs.env().model("product.product").browse([30]);
    seed(
        &product,
        vals! {
            "name": "Desk",
            "display_name": "Desk",
            "default_code": "DESK-1",
            "barcode": "123",
            "product_variant_count": 1,
            "uom_id": 5,
            "categ_id": 9,
        }
        .into(),
    )
    .await;
    let category = recs.env().model("product.category").browse([9]);
    seed(&category, vals! {"name": "Furniture"}.into()).await;
    let uom = recs.env().model("uom.uom").browse([5]);
    seed(&uom, vals! {"name": "Units"}.into()).await;
    let currency = recs.env().model("res.currency").browse([1]);
    seed(&currency, vals! {"name": "EUR"}.into()).await;
    let company = recs.env().model("res.company").browse([7]);
    seed(&company, vals! {"currency_id": 1}.into()).await;
    let user = recs.env().model("res.users").browse([1]);
    seed(&user, vals! {"company_id": 7}.into()).await;
    let data = v!({
        "active_model": "product.product",
        "active_ids": v!([30]),
        "quantities": v!([1, 5]),
        "display_pricelist_title": true,
        "pricelist_id": false,
        "date": false,
    });
    // the company comes from the context for the currency fallback
    let recs = recs.with_context(vals! {"allowed_company_ids": v!([7])});
    let ret = call_on_class(&recs, "_get_report_data", &[data, v!("pdf")], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let values = value.as_object().expect("a dict");
    // not a template report, and a pdf one
    assert!(!values.get("is_product_tmpl").cloned().unwrap_or(v!(true)).is_truthy());
    assert!(!values.get("is_html_type").cloned().unwrap_or(v!(true)).is_truthy());
    assert!(values.get("display_pricelist_title").cloned().unwrap_or(v!(false)).is_truthy());
    // one product row, sorted (a single row)
    let products = values.get("products").and_then(Value::as_slice).expect("the products");
    assert_eq!(products.len(), 1);
    let row = products[0].as_object().expect("a product row");
    assert_eq!(row.get("name").and_then(Value::as_str), Some("Desk"));
    assert_eq!(row.get("default_code").and_then(Value::as_str), Some("DESK-1"));
    assert_eq!(row.get("barcode").and_then(Value::as_str), Some("123"));
    assert_eq!(row.get("category").and_then(Value::as_str), Some("Furniture"));
    assert!(row.get("show_product_data").cloned().unwrap_or(v!(false)).is_truthy());
    // the uoms: the product uom, with the read(["id", "name"]) shape
    let uoms = row.get("uoms").and_then(Value::as_slice).expect("the uoms");
    assert_eq!(uoms.len(), 1);
    assert_eq!(uoms[0].get("id").and_then(Value::as_i64), Some(5));
    // the prices: the stub answers `10 * quantity` for each quantity
    let prices = row.get("price").and_then(Value::as_object).expect("the prices");
    let uom_prices = prices.get("5").and_then(Value::as_object).expect("the uom prices");
    assert_eq!(uom_prices.get("1").and_then(Value::to_f64), Some(10.0));
    assert_eq!(uom_prices.get("5").and_then(Value::to_f64), Some(50.0));
    // the currency fallback: the pricelist is falsy, so the company currency
    assert_eq!(values.get("currency").and_then(Value::as_i64), Some(1));
    // the date came from the context today (no date in the data)
    assert!(values.get("date").cloned().unwrap_or(Value::Null).as_date().is_some());
}

#[tokio::test]
async fn test_pricelist_report_sorts_the_products_by_category() {
    let recs = test_pricelist_report();
    // the superuser's company for the currency fallback
    let user = recs.env().model("res.users").browse([1]);
    seed(&user, vals! {"company_id": 7}.into()).await;
    let company = recs.env().model("res.company").browse([7]);
    seed(&company, vals! {"currency_id": 1}.into()).await;
    // two products whose category names order them opposite to their ids
    let first = recs.env().model("product.product").browse([30]);
    seed(
        &first,
        vals! {
            "name": "A",
            "display_name": "A",
            "default_code": false,
            "barcode": false,
            "categ_id": 9,
            "uom_id": false,
            "product_variant_count": 1
        }
        .into(),
    )
    .await;
    let second = recs.env().model("product.product").browse([31]);
    seed(
        &second,
        vals! {
            "name": "B",
            "display_name": "B",
            "default_code": false,
            "barcode": false,
            "categ_id": 8,
            "uom_id": false,
            "product_variant_count": 1
        }
        .into(),
    )
    .await;
    let categories = recs.env().model("product.category");
    seed(&categories.browse([9]), vals! {"name": "Zeta"}.into()).await;
    seed(&categories.browse([8]), vals! {"name": "Alpha"}.into()).await;
    let data = v!({
        "active_model": "product.product",
        "active_ids": v!([30, 31]),
        "quantities": v!([1]),
    });
    let ret = call_on_class(&recs, "_get_report_data", &[data, v!("html")], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let products = value
        .as_object()
        .and_then(|values| values.get("products").cloned())
        .and_then(|products| products.as_slice().map(<[Value]>::to_vec))
        .expect("the products");
    // Python: `products_data.sort(key=lambda x: x['category'] or '')` — Alpha first
    let names: Vec<&str> = products
        .iter()
        .map(|row| row.get("name").and_then(Value::as_str).unwrap_or(""))
        .collect();
    assert_eq!(names, vec!["B", "A"]);
}

#[tokio::test]
async fn test_pricelist_report_get_html_renders_through_ir_qweb() {
    let recs = test_pricelist_report();
    // the superuser's company for the currency fallback
    let user = recs.env().model("res.users").browse([1]);
    seed(&user, vals! {"company_id": 7}.into()).await;
    let company = recs.env().model("res.company").browse([7]);
    seed(&company, vals! {"currency_id": 1}.into()).await;
    // Python: `return self.env['ir.qweb']._render('product.report_pricelist_page', render_values)`
    let ret = call_on_class(&recs, "get_html", &[v!({})], &Object::new()).await.unwrap();
    let Ret::Value(value) = ret else { panic!("expected a value") };
    assert_eq!(value.as_str(), Some("<html>product.report_pricelist_page</html>"));
}

#[tokio::test]
async fn test_pricelist_report_get_product_data_with_variants() {
    let recs = test_pricelist_report();
    // a template with two variants: the row expands the variants and shows no
    // price of its own
    let template = recs.env().model("product.template").browse([100]);
    seed(
        &template,
        vals! {
            "name": "Desk",
            "display_name": "Desk",
            "default_code": false,
            "barcode": false,
            "product_variant_count": 2,
            "uom_id": false,
            "categ_id": false,
            "product_variant_ids": v!([30, 31]),
        }
        .into(),
    )
    .await;
    let uom = recs.env().model("uom.uom").browse([5]);
    seed(&uom, vals! {"name": "Units"}.into()).await;
    for variant_id in [30, 31] {
        let variant = recs.env().model("product.product").browse([variant_id]);
        seed(
            &variant,
            vals! {
                "name": "Desk",
                "display_name": format!("Desk ({variant_id})"),
                "default_code": false,
                "barcode": false,
                "product_variant_count": 0,
                "uom_id": 5,
                "categ_id": false,
            }
            .into(),
        )
        .await;
    }
    let pricelist = recs.env().model("product.pricelist").browse([4]);
    seed(&pricelist, vals! {"currency_id": false}.into()).await;
    let quantities = v!([1]);
    let date = v!("2026-01-01");
    let ret = call_on_class(
        &recs,
        "_get_product_data",
        &[],
        &vals! {
            "is_product_tmpl": true,
            "product": vals! {"model": "product.template", "ids": v!([100])},
            "pricelist": v!([4]),
            "quantities": quantities,
            "date": date,
        },
    )
    .await
    .unwrap();
    let Ret::Value(value) = ret else { panic!("expected a dict") };
    let row = value.as_object().expect("a product row");
    // a template row carries the variants
    let variants = row.get("variants").and_then(Value::as_slice).expect("the variants");
    assert_eq!(variants.len(), 2);
    // no product data shown on the template row
    assert!(!row.get("show_product_data").cloned().unwrap_or(v!(true)).is_truthy());
    // the variant rows carry the prices of the stub (10 * quantity)
    let variant_row = variants[0].as_object().expect("a variant row");
    assert_eq!(variant_row.get("name").and_then(Value::as_str), Some("Desk (30)"));
    let prices = variant_row.get("price").and_then(Value::as_object).expect("the prices");
    let uom_prices = prices.get("5").and_then(Value::as_object).expect("the uom prices");
    assert_eq!(uom_prices.get("1").and_then(Value::to_f64), Some(10.0));
}
