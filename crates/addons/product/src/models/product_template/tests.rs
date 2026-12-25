//! Tests of unit product-mdl-product_template: the registration tables of the
//! `product.template` model, the pricelist-rule domains, the barcode search
//! domain, the inverse-exclusion completion and the base unit price
//! (`product_template.py`, the parts that need no database — the fixture runs
//! over a null cursor whose queries succeed and return no rows).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldArgs, IndexSpec, MethodSpec};
use odoo_orm::method::{MethodCtx, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

use super::{defs, ProductTemplate, PRICE_CONTEXT_KEYS};

/// A bare `product.template` class over a null-cursor environment (no
/// database: the queries succeed and return no rows), with the unit's fields
/// and registered methods so that the dynamic self-calls resolve. The
/// registry-added `id` magic field and the base method chains are installed
/// like the registry composition does.
fn test_recs() -> Records {
    let mut registry = Registry::init("product_template_tests", Vec::new());
    let mut class = ModelClass::new("product.template", ProductTemplate.meta());
    let mut fields = ProductTemplate.fields();
    let mut id_field = odoo_orm::fields::FieldDef::id();
    id_field.setup_attrs("product.template", "id");
    fields.push(id_field);
    // the log-access columns of a `_log_access = True` model (the real
    // registry adds them; `_write` stamps write_uid/write_date)
    fields.push(odoo_orm::fields::FieldDef::many2one("create_uid", "res.users").string("Created by"));
    fields.push(odoo_orm::fields::FieldDef::datetime("create_date").string("Created on"));
    fields.push(odoo_orm::fields::FieldDef::many2one("write_uid", "res.users").string("Last Updated by"));
    fields.push(odoo_orm::fields::FieldDef::datetime("write_date").string("Last Updated on"));
    for field in fields {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs("product.template", &name);
        class.fields.insert(name, field);
    }
    // the unit's methods first, then the BaseModel implementations, so that a
    // `super()` through the chain reaches them
    let mut chains: std::collections::HashMap<String, Vec<odoo_orm::method::Method>> = std::collections::HashMap::new();
    for method in ProductTemplate.methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for method in odoo_orm::models::base_model_methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for (name, methods) in chains {
        class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
    }
    registry.set_model("product.template", Arc::new(class));
    odoo_orm::environments::Environment::null_cursor(Arc::new(registry)).model("product.template")
}

/// Invoke a registered method with no `super()` in its chain.
async fn call_method(recs: &Records, name: &str, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
    let func = ProductTemplate
        .methods()
        .into_iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("method {name} not registered"))
        .func;
    func(recs, args, kwargs, &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)).await
}

#[test]
fn test_meta_describes_the_python_class() {
    let meta: ModelMeta = ProductTemplate.meta();
    assert_eq!(ProductTemplate.module(), "product");
    // `_name = 'product.template'`, `_description = "Product"`
    assert_eq!(meta.name.as_deref(), Some("product.template"));
    assert_eq!(meta.description.as_deref(), Some("Product"));
    // `_inherit = ['mail.thread', 'mail.activity.mixin', 'image.mixin']`
    assert_eq!(
        meta.inherit,
        vec![
            "mail.thread".to_string(),
            "mail.activity.mixin".to_string(),
            "image.mixin".to_string()
        ]
    );
    // `_order = "is_favorite desc, name"`
    assert_eq!(meta.order.as_deref(), Some("is_favorite desc, name"));
    // `_check_company_auto = True`
    assert_eq!(meta.check_company_auto, Some(true));
    // `_is_favorite_index = models.Index("(is_favorite) WHERE is_favorite IS TRUE")`
    assert_eq!(meta.indexes.len(), 1);
    assert_eq!(meta.indexes[0].name, "_is_favorite_index");
    assert_eq!(meta.indexes[0].get_definition(), "INDEX (is_favorite) WHERE is_favorite IS TRUE");
}

#[test]
fn test_module_constant() {
    // PRICE_CONTEXT_KEYS (product_template.py:17)
    assert_eq!(PRICE_CONTEXT_KEYS, &["pricelist", "quantity", "uom", "date"]);
}

#[test]
fn test_fields_match_the_python_definitions() {
    let fields = ProductTemplate.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "name",
            "sequence",
            "description",
            "description_purchase",
            "description_sale",
            "type",
            "combo_ids",
            "service_tracking",
            "categ_id",
            "currency_id",
            "cost_currency_id",
            "list_price",
            "standard_price",
            "is_storable",
            "qty_available",
            "virtual_available",
            "incoming_qty",
            "outgoing_qty",
            "free_qty",
            "volume",
            "volume_uom_name",
            "weight",
            "weight_uom_name",
            "sale_ok",
            "purchase_ok",
            "uom_id",
            "uom_ids",
            "uom_name",
            "company_id",
            "seller_ids",
            "variant_seller_ids",
            "active",
            "color",
            "is_product_variant",
            "attribute_line_ids",
            "valid_product_template_attribute_line_ids",
            "import_attribute_values",
            "product_variant_ids",
            "product_variant_id",
            "product_variant_count",
            "show_qty_update_button",
            "barcode",
            "default_code",
            "pricelist_rule_ids",
            "fixed_pricelist_rule_ids",
            "product_document_ids",
            "product_document_count",
            "can_image_1024_be_zoomed",
            "has_configurable_attributes",
            "is_dynamically_created",
            "product_tooltip",
            "is_favorite",
            "product_tag_ids",
            "product_properties",
            "show_sales_price_page",
            "base_unit_count",
            "base_unit_id",
            "base_unit_price",
            "base_unit_name",
        ]
    );
    let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    // name: Char('Name', index='trigram', required=True, translate=True)
    let name = field("name");
    assert_eq!(name.index, Some(IndexSpec::Trigram));
    assert_eq!(name.required, Some(true));
    let FieldArgs::Char { translate, .. } = &name.args else { panic!("name is a char") };
    assert!(translate.is_some());
    // type: the three selection options, required, default 'consu'
    let type_ = field("type");
    let FieldArgs::Selection { selection, .. } = &type_.args else { panic!("type is a selection") };
    match selection.as_ref().expect("type has a selection") {
        odoo_orm::fields::SelectionSpec::Static(options) => {
            assert_eq!(
                options.iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>(),
                vec!["consu", "service", "combo"]
            );
        }
        _ => panic!("type has a static selection"),
    }
    assert_eq!(type_.required, Some(true));
    assert!(
        matches!(type_.default, Some(MethodSpec::Static(ref value)) if value.as_str() == Some("consu")),
        "type defaults to 'consu'"
    );
    // categ_id: the group_expand, index='btree_not_null', tracking, check_company
    let categ_id = field("categ_id");
    assert_eq!(categ_id.comodel(), Some("product.category"));
    assert!(matches!(
        &categ_id.group_expand,
        Some(odoo_orm::fields::GroupExpandSpec::Name("_read_group_categ_id"))
    ));
    assert_eq!(categ_id.index, Some(IndexSpec::BTreeNotNull));
    assert!(categ_id.tracking.is_some());
    let FieldArgs::Many2one { check_company, .. } = &categ_id.args else { panic!("categ_id is a many2one") };
    assert!(matches!(check_company, Some(true)));
    // currency_id: compute + compute_sql + compute_sudo
    let currency_id = field("currency_id");
    assert_eq!(currency_id.comodel(), Some("res.currency"));
    assert_eq!(currency_id.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_currency_id"));
    assert!(currency_id.has_compute_sql());
    assert_eq!(currency_id.compute_sudo, Some(true));
    // standard_price: compute/inverse/search, min_display_digits, group-limited
    let standard_price = field("standard_price");
    assert_eq!(standard_price.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_standard_price"));
    assert_eq!(standard_price.inverse.as_ref().and_then(|i| i.as_name()), Some("_set_standard_price"));
    assert_eq!(standard_price.search.as_ref().and_then(|s| s.as_name()), Some("_search_standard_price"));
    assert!(matches!(
        &standard_price.args,
        FieldArgs::Float { min_display_digits: Some(odoo_orm::fields::MinDisplayDigits::PrecisionName(name)), .. }
            if name == "Product Price"
    ));
    assert!(matches!(
        &standard_price.groups,
        Some(odoo_orm::fields::GroupsSpec::XmlIds(xml_ids)) if xml_ids == "base.group_user"
    ));
    // uom_id: the `_default_uom_id` method default, required, indexed
    let uom_id = field("uom_id");
    assert_eq!(uom_id.comodel(), Some("uom.uom"));
    assert!(matches!(&uom_id.default, Some(MethodSpec::Name("_default_uom_id"))));
    assert_eq!(uom_id.required, Some(true));
    assert_eq!(uom_id.index, Some(IndexSpec::BTree));
    // uom_ids: a many2many with the string domain `[('id', '!=', uom_id)]`
    let uom_ids = field("uom_ids");
    let FieldArgs::Many2many { domain, .. } = &uom_ids.args else { panic!("uom_ids is a many2many") };
    assert!(matches!(domain, DomainSpec::Expr(expr) if expr == "[('id', '!=', uom_id)]"));
    // pricelist_rule_ids / fixed_pricelist_rule_ids: the callable domains
    let pricelist_rule_ids = field("pricelist_rule_ids");
    let FieldArgs::One2many { comodel, inverse_name, domain, .. } = &pricelist_rule_ids.args else {
        panic!("pricelist_rule_ids is a one2many")
    };
    assert_eq!(comodel.as_deref(), Some("product.pricelist.item"));
    assert_eq!(inverse_name.as_deref(), Some("product_tmpl_id"));
    assert!(matches!(domain, DomainSpec::Callable(_)));
    let fixed_pricelist_rule_ids = field("fixed_pricelist_rule_ids");
    let FieldArgs::One2many { domain, .. } = &fixed_pricelist_rule_ids.args else {
        panic!("fixed_pricelist_rule_ids is a one2many")
    };
    assert!(matches!(domain, DomainSpec::Callable(_)));
    assert_eq!(fixed_pricelist_rule_ids.copy, Some(false));
    // product_document_ids: the lambda domain `[('res_model', '=', self._name)]`
    let product_document_ids = field("product_document_ids");
    let FieldArgs::One2many { comodel, inverse_name, domain, .. } = &product_document_ids.args else {
        panic!("product_document_ids is a one2many")
    };
    assert_eq!(comodel.as_deref(), Some("product.document"));
    assert_eq!(inverse_name.as_deref(), Some("res_id"));
    assert!(matches!(domain, DomainSpec::Callable(_)));
    // product_tag_ids: the explicit relation table
    let product_tag_ids = field("product_tag_ids");
    let FieldArgs::Many2many { relation, .. } = &product_tag_ids.args else {
        panic!("product_tag_ids is a many2many")
    };
    assert_eq!(relation.as_deref(), Some("product_tag_product_template_rel"));
    // product_properties: Properties('Properties', definition=..., copy=True)
    let product_properties = field("product_properties");
    assert_eq!(product_properties.ty, odoo_orm::fields::FieldType::Properties);
    let FieldArgs::Properties { definition, .. } = &product_properties.args else {
        panic!("product_properties is a properties field")
    };
    assert_eq!(definition.as_deref(), Some("categ_id.product_properties_definition"));
    assert_eq!(product_properties.copy, Some(true));
    // base_unit_count: digits=0 (NUMERIC without fixed precision), required, default 0
    let base_unit_count = field("base_unit_count");
    let FieldArgs::Float { digits, .. } = &base_unit_count.args else { panic!("base_unit_count is a float") };
    assert!(matches!(digits, Some(odoo_orm::fields::FloatDigits::NoPrecision)));
    assert_eq!(base_unit_count.required, Some(true));
    assert_eq!(base_unit_count.store, Some(true));
    assert!(matches!(
        base_unit_count.default,
        Some(MethodSpec::Static(ref value)) if value.to_i64() == Some(0)
    ));
    // base_unit_price: Monetary in currency_id
    let base_unit_price = field("base_unit_price");
    let FieldArgs::Monetary { currency_field } = &base_unit_price.args else {
        panic!("base_unit_price is a monetary")
    };
    assert_eq!(currency_field.as_deref(), Some("currency_id"));
}

#[test]
fn test_methods_registered_in_python_order() {
    let methods = ProductTemplate.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_check_company_domain",
            "default_get",
            "_default_uom_id",
            "_read_group_categ_id",
            "_domain_pricelist_rule_ids",
            "_domain_fixed_pricelist_rule_ids",
            "_compute_service_tracking",
            "_compute_purchase_ok",
            "_compute_product_document_count",
            "_compute_can_image_1024_be_zoomed",
            "_compute_has_configurable_attributes",
            "_compute_is_dynamically_created",
            "_compute_product_variant_id",
            "_get_barcodes_by_company",
            "_get_barcode_search_domain",
            "_check_duplicated_template_barcodes",
            "_check_duplicated_variant_barcodes",
            "_check_barcode_uniqueness",
            "_compute_currency_id",
            "_compute_sql_currency_id",
            "_compute_cost_currency_id",
            "_compute_sql_cost_currency_id",
            "_compute_template_field_from_variant_field",
            "_set_product_variant_field",
            "_compute_standard_price",
            "_set_standard_price",
            "_search_standard_price",
            "_compute_is_storable",
            "_compute_show_qty_update_button",
            "_compute_quantities",
            "_compute_quantities_dict",
            "_search_qty_available",
            "_set_qty_available",
            "_search_incoming_qty",
            "_search_outgoing_qty",
            "_search_virtual_available",
            "_compute_volume",
            "_set_volume",
            "_compute_weight",
            "_set_weight",
            "_compute_is_product_variant",
            "_compute_barcode",
            "_set_barcode",
            "_compute_show_sales_price_page",
            "_get_weight_uom_id_from_ir_config_parameter",
            "_get_length_uom_id_from_ir_config_parameter",
            "_get_volume_uom_id_from_ir_config_parameter",
            "_get_weight_uom_name_from_ir_config_parameter",
            "_get_length_uom_name_from_ir_config_parameter",
            "_get_volume_uom_name_from_ir_config_parameter",
            "_compute_weight_uom_name",
            "_compute_volume_uom_name",
            "_compute_product_variant_count",
            "_onchange_standard_price",
            "_onchange_default_code",
            "_compute_default_code",
            "_set_default_code",
            "_compute_product_tooltip",
            "_prepare_tooltip",
            "_onchange_type",
            "_onchange_uom_id",
            "_check_combo_ids_not_empty",
            "_check_sale_combo_ids",
            "_get_related_fields_variant_template",
            "_compute_import_attribute_values",
            "_inverse_import_attribute_values",
            "_compute_base_unit_count",
            "_set_base_unit_count",
            "_compute_base_unit_id",
            "_set_base_unit_id",
            "_get_base_unit_price",
            "_compute_base_unit_price",
            "_compute_base_unit_name",
            "load",
            "create",
            "write",
            "action_archive",
            "copy",
            "_compute_display_name",
            "_search_display_name",
            "name_search",
            "action_open_label_layout",
            "action_open_documents",
            "action_open_packaging_barcodes",
            "_get_product_price_context",
            "_get_attributes_extra_price",
            "_price_compute",
            "_create_variant_ids",
            "_prepare_variant_values",
            "has_dynamic_attributes",
            "_compute_valid_product_template_attribute_line_ids",
            "_get_possible_variants",
            "_get_attribute_exclusions",
            "_complete_inverse_exclusions",
            "_get_own_attribute_exclusions",
            "_get_mapped_attribute_names",
            "_filter_combinations_impossible_by_config",
            "_is_combination_possible_by_config",
            "_is_combination_possible",
            "_get_variant_for_combination",
        ]
    );
}

#[test]
fn test_decorator_flags() {
    let methods = ProductTemplate.methods();
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("default_get").model);
    assert!(flags_of("_domain_fixed_pricelist_rule_ids").model);
    assert!(flags_of("load").model);
    assert!(flags_of("_search_display_name").model);
    assert!(flags_of("name_search").model);
    assert!(flags_of("_get_weight_uom_id_from_ir_config_parameter").model);
    assert!(flags_of("_complete_inverse_exclusions").model);
    // @api.model_create_multi
    assert!(flags_of("create").create_multi);
    // @api.readonly
    assert!(flags_of("action_open_documents").readonly);
    // @api.ormcache()
    assert!(flags_of("_default_uom_id").ormcache.is_some());
    // @api.depends(...)
    assert_eq!(flags_of("_compute_service_tracking").depends, vec!["type"]);
    assert_eq!(
        flags_of("_compute_can_image_1024_be_zoomed").depends,
        vec!["image_1920", "image_1024"]
    );
    assert_eq!(
        flags_of("_compute_has_configurable_attributes").depends,
        vec![
            "attribute_line_ids",
            "attribute_line_ids.value_ids",
            "attribute_line_ids.attribute_id.create_variant",
            "attribute_line_ids.attribute_id.display_type",
            "attribute_line_ids.value_ids.is_custom",
        ]
    );
    assert_eq!(
        flags_of("_compute_standard_price").depends,
        vec!["product_variant_ids.standard_price"]
    );
    assert_eq!(flags_of("_compute_standard_price").depends_context, vec!["company"]);
    assert_eq!(
        flags_of("_compute_display_name").depends_context,
        vec!["formatted_display_name", "display_default_code"]
    );
    // @api.onchange(...)
    assert_eq!(flags_of("_onchange_standard_price").onchange, vec!["standard_price"]);
    assert_eq!(flags_of("_onchange_type").onchange, vec!["type"]);
    assert_eq!(flags_of("_onchange_uom_id").onchange, vec!["uom_id"]);
    // @api.constrains(...)
    assert_eq!(flags_of("_check_combo_ids_not_empty").constrains, vec!["type", "combo_ids"]);
    assert_eq!(
        flags_of("_check_sale_combo_ids").constrains,
        vec!["type", "combo_ids", "sale_ok"]
    );
}

#[test]
fn test_defs_lists_product_template() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].meta().name.as_deref(), Some("product.template"));
}

#[tokio::test]
async fn test_domain_pricelist_rule_ids() {
    let recs = test_recs();
    let domain_value = match call_method(&recs, "_domain_pricelist_rule_ids", &[], &Object::new()).await {
        Ok(Ret::Value(value)) => value,
        other => panic!("_domain_pricelist_rule_ids returned {other:?}"),
    };
    // the legacy shape of `(A | B) & (C | D | E)` — the prefix form the
    // port's `Domain.iter_legacy` folds to
    let leaf = |field: &str, operator: &str, value: Value| {
        Value::from_vec(vec![Value::from(field), Value::from(operator), value])
    };
    let expected = Value::from_vec(vec![
        Value::from("&"),
        Value::from("|"),
        leaf("pricelist_id", "=", Value::Bool(false)),
        leaf("pricelist_id.active", "=", Value::Bool(true)),
        Value::from("|"),
        Value::from("|"),
        leaf("product_tmpl_id.active", "=", Value::Bool(false)),
        leaf("product_id", "=", Value::Bool(false)),
        leaf("product_id.active", "=", Value::Bool(true)),
    ]);
    assert_eq!(domain_value.py_repr(), expected.py_repr());
    // and the domain parses back
    odoo_orm::domains::Domain::new_internal(&domain_value).expect("the domain parses back");
}

#[tokio::test]
async fn test_domain_fixed_pricelist_rule_ids() {
    let recs = test_recs();
    let domain_value = match call_method(&recs, "_domain_fixed_pricelist_rule_ids", &[], &Object::new()).await {
        Ok(Ret::Value(value)) => value,
        other => panic!("_domain_fixed_pricelist_rule_ids returned {other:?}"),
    };
    // Python: `self._domain_pricelist_rule_ids() & Domain('compute_price', '=', 'fixed')`
    let leaf = |field: &str, operator: &str, value: Value| {
        Value::from_vec(vec![Value::from(field), Value::from(operator), value])
    };
    let expected = Value::from_vec(vec![
        Value::from("&"),
        Value::from("&"),
        Value::from("|"),
        leaf("pricelist_id", "=", Value::Bool(false)),
        leaf("pricelist_id.active", "=", Value::Bool(true)),
        Value::from("|"),
        Value::from("|"),
        leaf("product_tmpl_id.active", "=", Value::Bool(false)),
        leaf("product_id", "=", Value::Bool(false)),
        leaf("product_id.active", "=", Value::Bool(true)),
        leaf("compute_price", "=", Value::from("fixed")),
    ]);
    assert_eq!(domain_value.py_repr(), expected.py_repr());
}

#[tokio::test]
async fn test_get_barcode_search_domain() {
    let recs = test_recs();
    // Python: `domain = [('barcode', 'in', barcodes_within_company)]`
    let domain = match call_method(
        &recs,
        "_get_barcode_search_domain",
        &[v!(["A", "B"]), v!(5)],
        &Object::new(),
    )
    .await
    {
        Ok(Ret::Value(value)) => value,
        other => panic!("_get_barcode_search_domain returned {other:?}"),
    };
    let terms = domain.as_slice().expect("a domain list");
    assert_eq!(terms.len(), 2);
    assert_eq!(
        terms[0].py_repr(),
        "['barcode', 'in', ['A', 'B']]"
    );
    // Python: `('company_id', 'in', (False, company_id))` — a tuple
    assert_eq!(terms[1].py_repr(), "['company_id', 'in', (False, 5)]");
    // no company: the company leaf is absent
    let domain = match call_method(&recs, "_get_barcode_search_domain", &[v!(["A"]), v!(false)], &Object::new())
        .await
    {
        Ok(Ret::Value(value)) => value,
        other => panic!("_get_barcode_search_domain returned {other:?}"),
    };
    let terms = domain.as_slice().expect("a domain list");
    assert_eq!(terms.len(), 1);
}

#[tokio::test]
async fn test_check_barcode_uniqueness_skips_on_context() {
    let recs = test_recs();
    // Python: `if self.env.context.get('skip_barcode_uniqueness_check'): return`
    let skipped = recs.with_context(vals! {"skip_barcode_uniqueness_check": true});
    let ret = call_method(&skipped, "_check_barcode_uniqueness", &[], &Object::new()).await;
    assert!(matches!(ret, Ok(Ret::None)));
}

#[tokio::test]
async fn test_check_duplicated_template_barcodes_without_duplicates() {
    let recs = test_recs();
    // over the null cursor the _read_group finds no group, so no duplicate is
    // reported and the check passes
    let ret = call_method(&recs, "_check_duplicated_template_barcodes", &[v!(["A"]), v!(1)], &Object::new()).await;
    assert!(matches!(ret, Ok(Ret::None)), "_check_duplicated_template_barcodes returned {ret:?}");
}

#[tokio::test]
async fn test_complete_inverse_exclusions() {
    let recs = test_recs();
    // Python: `{1: [2, 3], 2: [4]}` -> the inverse of each exclusion is added
    let exclusions = vals! {"1": v!([2, 3]), "2": v!([4])};
    let ret = call_method(&recs, "_complete_inverse_exclusions", &[Value::Object(exclusions)], &Object::new()).await;
    let result = match ret {
        Ok(Ret::Value(value)) => value,
        other => panic!("_complete_inverse_exclusions returned {other:?}"),
    };
    let result = result.as_object().expect("a dict");
    let ids_of = |key: &str| -> Vec<i64> {
        result
            .get(key)
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default()
    };
    assert_eq!(ids_of("1"), vec![2, 3]);
    // key 2 gains the inverse of (1 -> 2)
    assert_eq!(ids_of("2"), vec![4, 1]);
    // the plain inverses
    assert_eq!(ids_of("3"), vec![1]);
    assert_eq!(ids_of("4"), vec![2]);
}

#[tokio::test]
async fn test_get_base_unit_price() {
    let recs = test_recs().browse([1]);
    // Python: `return self.base_unit_count and price / self.base_unit_count`
    recs.update_cache(vals! {"base_unit_count": 0.0}, false).await.unwrap();
    let price = call_method(&recs, "_get_base_unit_price", &[v!(10.0)], &Object::new()).await;
    match price {
        Ok(Ret::Value(value)) => assert_eq!(value.py_repr(), "0.0"), // the falsy count is returned
        other => panic!("_get_base_unit_price returned {other:?}"),
    }
    recs.update_cache(vals! {"base_unit_count": 0.5}, false).await.unwrap();
    let price = call_method(&recs, "_get_base_unit_price", &[v!(10.0)], &Object::new()).await;
    match price {
        Ok(Ret::Value(value)) => assert_eq!(value.to_f64(), Some(20.0)),
        other => panic!("_get_base_unit_price returned {other:?}"),
    }
}

#[tokio::test]
async fn test_prepare_tooltip() {
    let recs = test_recs().browse([1]);
    // a combo product
    recs.update_cache(vals! {"type": "combo"}, false).await.unwrap();
    let tooltip = call_method(&recs, "_prepare_tooltip", &[], &Object::new()).await;
    match tooltip {
        Ok(Ret::Value(value)) => assert_eq!(
            value.as_str(),
            Some("Combos allow to choose one product amongst a selection of choices per category.")
        ),
        other => panic!("_prepare_tooltip returned {other:?}"),
    }
    // any other type gives the empty tooltip
    recs.update_cache(vals! {"type": "consu"}, false).await.unwrap();
    let tooltip = call_method(&recs, "_prepare_tooltip", &[], &Object::new()).await;
    match tooltip {
        Ok(Ret::Value(value)) => assert_eq!(value.as_str(), Some("")),
        other => panic!("_prepare_tooltip returned {other:?}"),
    }
}

#[tokio::test]
async fn test_import_attribute_values_compute_and_inverse() {
    let recs = test_recs().browse([1]);
    // Python: `self.import_attribute_values = ''` — the compute runs on a cache
    // miss through the field machinery (the assignment is protected there, like
    // the Python compute), and stores the empty string
    let value = recs.get("import_attribute_values").await.expect("the compute provides the value");
    assert_eq!(value.as_str(), Some(""), "import_attribute_values must be the empty string");
    // Python: `raise ValueError('This field can only be used to import products.')`
    let ret = call_method(&recs, "_inverse_import_attribute_values", &[], &Object::new()).await;
    assert!(ret.is_err(), "the inverse always raises");
}

#[tokio::test]
async fn test_get_related_fields_variant_template() {
    let recs = test_recs();
    let ret = call_method(&recs, "_get_related_fields_variant_template", &[], &Object::new()).await;
    match ret {
        Ok(Ret::Value(value)) => assert_eq!(
            Vec::<String>::from_value(&value).unwrap(),
            vec!["barcode", "default_code", "standard_price", "volume", "weight", "product_properties"]
        ),
        other => panic!("_get_related_fields_variant_template returned {other:?}"),
    }
}

#[tokio::test]
async fn test_product_document_ids_lambda_domain() {
    // the `domain=lambda self: [('res_model', '=', self._name)]` of
    // product_document_ids — a callable taking the recordset
    let fields = ProductTemplate.fields();
    let field = fields.iter().find(|f| f.name == "product_document_ids").unwrap();
    let FieldArgs::One2many { domain, .. } = &field.args else { panic!("product_document_ids is a one2many") };
    let DomainSpec::Callable(closure) = domain else { panic!("the lambda domain is callable") };
    let recs = test_recs().browse([1]);
    let ret = closure(
        &recs,
        &[],
        &Object::new(),
        &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0),
    )
    .await;
    match ret {
        Ok(Ret::Value(value)) => {
            let terms = value.as_slice().expect("a domain list");
            assert_eq!(terms.len(), 1);
            assert_eq!(terms[0].py_repr(), "['res_model', '=', 'product.template']");
        }
        other => panic!("the lambda domain returned {other:?}"),
    }
}
