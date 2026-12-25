//! Port of `odoo/addons/product/models: product_template_attribute_line.py
//! (283), product_template_attribute_value.py (229), product_uom.py (52),
//! res_company.py (69), res_config_settings.py (45), res_country_group.py
//! (15), res_currency.py (25), res_groups.py (15), res_partner.py (72),
//! uom_uom.py (32)` (unit product-mdl-product_template_attribute_line).
//!
//! One submodule per Python file under `product_template_attribute_line/`,
//! each holding the `ModelDef` of its classes and the bodies of their
//! methods: `product_template_attribute_line`
//! (`product.template.attribute.line`), `product_template_attribute_value`
//! (`product.template.attribute.value`), `product_uom` (`product.uom`),
//! `res_company` (the `res.company` extension), `res_config_settings` (the
//! `res.config.settings` extension), `res_country_group` (the
//! `res.country.group` extension), `res_currency` (the `res.currency`
//! extension), `res_groups` (the `res.groups` extension), `res_partner` (the
//! `res.partner` extension) and `uom_uom` (the `uom.uom` extension).
//!
//! The variant machinery of the two attribute models works on
//! `product.template` / `product.product` / `product.pricelist`, which are
//! ported by the other units of the addon, so every cross-model call goes
//! through the method chain (`recs.call`), like the Python dispatch.
//! Recordsets travel the dynamic calls as ids (contract §13).

#[path = "product_template_attribute_line/product_template_attribute_line.rs"]
pub mod product_template_attribute_line_ext;
#[path = "product_template_attribute_line/product_template_attribute_value.rs"]
pub mod product_template_attribute_value;
#[path = "product_template_attribute_line/product_uom.rs"]
pub mod product_uom;
#[path = "product_template_attribute_line/res_company.rs"]
pub mod res_company;
#[path = "product_template_attribute_line/res_config_settings.rs"]
pub mod res_config_settings;
#[path = "product_template_attribute_line/res_country_group.rs"]
pub mod res_country_group;
#[path = "product_template_attribute_line/res_currency.rs"]
pub mod res_currency;
#[path = "product_template_attribute_line/res_groups.rs"]
pub mod res_groups;
#[path = "product_template_attribute_line/res_partner.rs"]
pub mod res_partner;
#[path = "product_template_attribute_line/uom_uom.rs"]
pub mod uom_uom;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as its ids, contract §13; the receiver browses them back on
// the model it knows).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value), as database ids.
pub(crate) fn db_ids_of_value(value: &Value) -> Vec<i64> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(*id),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(Value::as_i64));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `Object` a dynamic call returned (Python: a dict result).
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret_value(ret, what)? {
        Value::Object(object) => Ok(object),
        value @ (Value::Bool(false) | Value::Null) => {
            let _ = value;
            Ok(Object::new())
        }
        value => Err(OdooError::internal(format!(
            "{what} did not return a dict, got {}",
            value.py_repr()
        ))),
    }
}

/// The recordset a dynamic call returned (Python: a recordset result).
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Err(OdooError::internal(format!("{what} did not return a recordset"))),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The recordset a dynamic call returned, when the method may hand back the
/// ids of the recordset instead of a `Ret::Records` (contract §13 allows
/// both shapes across a dynamic call): the ids are browsed on the model of
/// the receiver (Python: a recordset result, `Ret::None` the empty one).
pub(crate) fn ret_records_or_ids(ret: Ret, recs: &Records, _what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::None => Ok(recs.browse(())),
        Ret::Value(value) => {
            let ids = db_ids_of_value(&value);
            Ok(recs.env().model(recs.model_name()).browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>()))
        }
    }
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(product_template_attribute_line_ext::ProductTemplateAttributeLine),
        Arc::new(product_template_attribute_value::ProductTemplateAttributeValue),
        Arc::new(product_uom::ProductUom),
        Arc::new(res_company::ResCompany),
        Arc::new(res_config_settings::ResConfigSettings),
        Arc::new(res_country_group::ResCountryGroup),
        Arc::new(res_currency::ResCurrency),
        Arc::new(res_groups::ResGroups),
        Arc::new(res_partner::ResPartner),
        Arc::new(uom_uom::UomUom),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::method::{Method, MethodCtx, MethodFn};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of a `ModelDef`.
    fn fn_of(def: &dyn ModelDef, name: &str) -> MethodFn {
        def.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    #[test]
    fn test_defs_lists_the_ten_classes_in_python_file_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("product.template.attribute.line".to_string()),
                Some("product.template.attribute.value".to_string()),
                Some("product.uom".to_string()),
                // the pure extensions have no _name
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ]
        );
        // every class is ported by the addon `product`
        assert!(defs.iter().all(|def| def.module() == "product"));
        // the extensions inherit the right models
        let inherits: Vec<Vec<String>> = defs.iter().map(|def| def.meta().inherit.clone()).collect();
        assert_eq!(
            inherits,
            vec![
                Vec::new(),
                Vec::new(),
                Vec::new(),
                vec!["res.company".to_string()],
                vec!["res.config.settings".to_string()],
                vec!["res.country.group".to_string()],
                vec!["res.currency".to_string()],
                vec!["res.groups".to_string()],
                vec!["res.partner".to_string()],
                vec!["uom.uom".to_string()],
            ]
        );
    }

    #[test]
    fn test_attribute_line_meta_fields_and_methods_match_the_python_definitions() {
        let def = product_template_attribute_line_ext::ProductTemplateAttributeLine;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.template.attribute.line"));
        assert_eq!(meta.rec_name.as_deref(), Some("attribute_id"));
        assert_eq!(meta.rec_names_search.as_deref(), Some(&["attribute_id".to_string(), "value_ids".to_string()][..]));
        assert_eq!(meta.description.as_deref(), Some("Product Template Attribute Line"));
        assert_eq!(meta.order.as_deref(), Some("sequence, attribute_id, id"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "active",
                "product_tmpl_id",
                "sequence",
                "attribute_id",
                "value_ids",
                "value_count",
                "product_template_value_ids",
            ]
        );
        let active = fields.iter().find(|f| f.name == "active").unwrap();
        assert!(matches!(&active.default, Some(odoo_orm::fields::MethodSpec::Static(value)) if value == &v!(true)));
        let value_ids = fields.iter().find(|f| f.name == "value_ids").unwrap();
        assert_eq!(value_ids.args.comodel(), Some("product.attribute.value"));
        let value_count = fields.iter().find(|f| f.name == "value_count").unwrap();
        assert_eq!(value_count.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_value_count"));
        assert_eq!(value_count.store, Some(true));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_value_count",
                "_onchange_attribute_id",
                "_check_valid_values",
                "create",
                "write",
                "unlink",
                "_update_product_template_attribute_values",
                "_without_no_variant_attributes",
                "_is_configurable",
                "action_open_attribute_values",
            ]
        );
        let create = methods.iter().find(|m| m.name == "create").unwrap();
        assert!(create.flags.model && create.flags.create_multi);
        let constrains = methods.iter().find(|m| m.name == "_check_valid_values").unwrap();
        assert_eq!(constrains.flags.constrains, vec!["active", "value_ids", "attribute_id"]);
        let readonly = methods.iter().find(|m| m.name == "action_open_attribute_values").unwrap();
        assert!(readonly.flags.readonly);
    }

    #[test]
    fn test_attribute_value_meta_fields_and_methods_match_the_python_definitions() {
        let def = product_template_attribute_value::ProductTemplateAttributeValue;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.template.attribute.value"));
        assert_eq!(meta.description.as_deref(), Some("Product Template Attribute Value"));
        assert_eq!(
            meta.order.as_deref(),
            Some("sequence, attribute_line_id, product_attribute_value_id, id")
        );
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "attribute_value_unique");

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "ptav_active",
                "name",
                "sequence",
                "product_attribute_value_id",
                "attribute_line_id",
                "price_extra",
                "currency_id",
                "show_price_extra",
                "excluded_value_ids",
                "product_tmpl_id",
                "attribute_id",
                "ptav_product_variant_ids",
                "html_color",
                "is_custom",
                "display_type",
                "color",
                "image",
            ]
        );
        let color = fields.iter().find(|f| f.name == "color").unwrap();
        assert!(matches!(color.default, Some(odoo_orm::fields::MethodSpec::Name("_get_default_color"))));
        let variants = fields.iter().find(|f| f.name == "ptav_product_variant_ids").unwrap();
        assert_eq!(variants.args.comodel(), Some("product.product"));
        assert_eq!(variants.readonly, Some(true));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_default_color",
                "_check_valid_values",
                "create",
                "write",
                "unlink",
                "_compute_display_name",
                "_only_active",
                "_without_no_variant_attributes",
                "_ids2str",
                "_get_combination_name",
                "_filter_single_value_lines",
                "_are_other_values_of_line_archived_and_unused",
                "_is_from_single_value_line",
                "action_edit_product_attribute_value",
            ]
        );
        let depends_context = methods.iter().find(|m| m.name == "_compute_display_name").unwrap();
        assert_eq!(depends_context.flags.depends_context, vec!["display_attribute_name"]);
        assert_eq!(depends_context.flags.depends, vec!["attribute_id"]);
    }

    #[test]
    fn test_product_uom_meta_fields_and_methods_match_the_python_definitions() {
        let def = product_uom::ProductUom;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.uom"));
        assert_eq!(meta.description.as_deref(), Some("Link between products and their UoMs"));
        assert_eq!(meta.rec_name.as_deref(), Some("barcode"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "barcode_uniq");
        assert_eq!(meta.sql_constraints[0].definition, "unique(barcode)");

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["uom_id", "product_id", "barcode", "company_id", "allowed_uom_ids"]);
        let barcode = fields.iter().find(|f| f.name == "barcode").unwrap();
        assert_eq!(barcode.index, Some(odoo_orm::fields::IndexSpec::BTreeNotNull));

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_check_barcode_uniqueness", "_compute_allowed_uom_ids", "action_open_label_layout"]);
        let constrains = methods.iter().find(|m| m.name == "_check_barcode_uniqueness").unwrap();
        assert_eq!(constrains.flags.constrains, vec!["barcode"]);
    }

    /// A registry with the attribute models and their comodels on the null
    /// cursor; the unit's methods ride on top of the base ones.
    fn test_env() -> Environment {
        let mut registry = Registry::init("ptal_test", Vec::new());
        let mut install = |name: &str, def: &dyn ModelDef| {
            let class = ModelClass::new(name, def.meta());
            let mut fields = bare_fields();
            fields.extend(def.fields());
            install_class(&mut registry, class, name, fields, def.methods());
        };
        install(
            "product.template.attribute.line",
            &product_template_attribute_line_ext::ProductTemplateAttributeLine,
        );
        install(
            "product.template.attribute.value",
            &product_template_attribute_value::ProductTemplateAttributeValue,
        );
        // the comodels and navigation targets, ported by the other units: bare
        // classes with the fields these tests navigate through
        let comodel_fields: Vec<(&str, Vec<FieldDef>)> = vec![
            (
                "product.attribute",
                vec![
                    FieldDef::char("create_variant"),
                    FieldDef::selection("display_type", odoo_orm::fields::SelectionSpec::Static(Vec::new())),
                ],
            ),
            (
                "product.attribute.value",
                vec![FieldDef::boolean("is_custom"), FieldDef::float("default_extra_price")],
            ),
            ("res.currency", vec![]),
            ("res.users", vec![]),
            ("uom.uom", vec![]),
        ];
        for (name, extra_fields) in comodel_fields {
            let class = ModelClass::new(name, ModelMeta::new(name));
            let mut fields = bare_fields();
            fields.extend(extra_fields);
            install_class(&mut registry, class, name, fields, Vec::new());
        }
        Environment::null_cursor(Arc::new(registry))
    }

    /// The fields every test class needs: the magic columns the flush walks
    /// (`create_uid`, ...) plus the label fields.
    fn bare_fields() -> Vec<FieldDef> {
        vec![
            FieldDef::id(),
            FieldDef::char("display_name"),
            FieldDef::char("name"),
            FieldDef::many2one("create_uid", "res.users"),
            FieldDef::datetime("create_date"),
            FieldDef::many2one("write_uid", "res.users"),
            FieldDef::datetime("write_date"),
        ]
    }

    /// Fill the relation table and columns of a m2m whose Python declaration
    /// leaves them implicit (the registry setup computes them at load time,
    /// which the bare test registry does not run).
    fn fill_implicit_m2m(field: &mut FieldDef) {
        if let odoo_orm::fields::FieldArgs::Many2many { relation, column1, column2, .. } = &mut field.args {
            let is_empty = |value: &Option<String>| value.as_deref().map(str::is_empty).unwrap_or(true);
            if is_empty(relation) {
                *relation = Some("test_rel".to_string());
            }
            if is_empty(column1) {
                *column1 = Some("col1_id".to_string());
            }
            if is_empty(column2) {
                *column2 = Some("col2_id".to_string());
            }
        }
    }

    /// Setup the fields into the class, install the method chains and register
    /// the class on the registry.
    fn install_class(
        registry: &mut Registry, mut class: ModelClass, name: &str, fields: Vec<FieldDef>, own: Vec<Method>,
    ) {
        for field in fields {
            let fname = field.name.clone();
            let mut field = field;
            fill_implicit_m2m(&mut field);
            field.setup_attrs(name, &fname);
            class.fields.insert(fname, field);
        }
        install_base_chains(&mut class, own);
        registry.set_model(name, Arc::new(class));
    }

    /// Install the base methods on a bare test class, with ``own`` first in
    /// each chain (the registry composition order).
    fn install_base_chains(class: &mut ModelClass, own: Vec<Method>) {
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in own {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
    }

    /// A fresh `MethodCtx` positioned on a single-method chain: enough for the
    /// method bodies that never call `super()`.
    fn no_ctx() -> MethodCtx {
        MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0)
    }

    #[tokio::test]
    async fn test_compute_value_count_of_empty_values() {
        let env = test_env();
        let recs = env.model("product.template.attribute.line").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"value_count": 0}, false).await.unwrap();
        fn_of(&product_template_attribute_line_ext::ProductTemplateAttributeLine, "_compute_value_count")(
            &recs,
            &[],
            &Object::new(),
            &mut no_ctx(),
        )
        .await
        .unwrap();
        // the null cursor has no relation row: the m2m reads empty
        assert_eq!(recs.get("value_count").await.unwrap(), v!(0));
    }

    #[tokio::test]
    async fn test_ids2str_sorts_the_ids() {
        let env = test_env();
        let recs = env.model("product.template.attribute.value").browse(vec![Id::Db(3), Id::Db(1), Id::Db(2)]);
        let ret = fn_of(&product_template_attribute_value::ProductTemplateAttributeValue, "_ids2str")(
            &recs,
            &[],
            &Object::new(),
            &mut no_ctx(),
        )
        .await
        .unwrap();
        assert_eq!(super::ret_value(ret, "_ids2str").unwrap(), v!("1,2,3"));
    }

    #[tokio::test]
    async fn test_is_configurable_with_multi_display_type() {
        let env = test_env();
        // the attribute record cached on the line (display_type 'multi')
        let attribute = env.model("product.attribute").browse(vec![Id::Db(1)]);
        attribute.update_cache(vals! {"display_type": "multi"}, false).await.unwrap();
        let recs = env.model("product.template.attribute.line").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"attribute_id": 1}, false).await.unwrap();
        let ret = fn_of(&product_template_attribute_line_ext::ProductTemplateAttributeLine, "_is_configurable")(
            &recs,
            &[],
            &Object::new(),
            &mut no_ctx(),
        )
        .await
        .unwrap();
        assert_eq!(super::ret_value(ret, "_is_configurable").unwrap(), v!(true));
    }

    #[tokio::test]
    async fn test_is_configurable_with_radio_display_type_and_no_values() {
        let env = test_env();
        let attribute = env.model("product.attribute").browse(vec![Id::Db(1)]);
        attribute.update_cache(vals! {"display_type": "radio"}, false).await.unwrap();
        let recs = env.model("product.template.attribute.line").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"attribute_id": 1}, false).await.unwrap();
        let ret = fn_of(&product_template_attribute_line_ext::ProductTemplateAttributeLine, "_is_configurable")(
            &recs,
            &[],
            &Object::new(),
            &mut no_ctx(),
        )
        .await
        .unwrap();
        // no values, not multi, and `value_ids.is_custom` of the empty m2m is
        // falsy (the Python short-circuit keeps the multi-record access away)
        assert_eq!(super::ret_value(ret, "_is_configurable").unwrap(), v!(false));
    }

    #[tokio::test]
    async fn test_compute_display_name_with_and_without_the_attribute_name() {
        let env = test_env();
        let attribute = env.model("product.attribute").browse(vec![Id::Db(1)]);
        attribute.update_cache(vals! {"name": "Color"}, false).await.unwrap();
        let recs = env.model("product.template.attribute.value").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"name": "Red", "attribute_id": 1}, false).await.unwrap();
        let def = product_template_attribute_value::ProductTemplateAttributeValue;
        // the default: `Color: Red`
        fn_of(&def, "_compute_display_name")(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(recs.get("display_name").await.unwrap(), v!("Color: Red"));
        // `display_attribute_name=False` in the context: the plain value name
        let without_attribute = recs.with_context(vals! {"display_attribute_name": false});
        fn_of(&def, "_compute_display_name")(&without_attribute, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        assert_eq!(recs.get("display_name").await.unwrap(), v!("Red"));
    }

    #[tokio::test]
    async fn test_is_from_single_value_line_without_values() {
        let env = test_env();
        let recs = env.model("product.template.attribute.value").browse(vec![Id::Db(1)]);
        // the line of the value (cached: the record itself does not exist on
        // the null cursor), whose values o2m reads empty
        recs.update_cache(vals! {"attribute_line_id": 1}, false).await.unwrap();
        let def = product_template_attribute_value::ProductTemplateAttributeValue;
        // the line has no value: neither branch counts exactly one
        let ret = fn_of(&def, "_is_from_single_value_line")(&recs, &[v!(true)], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        assert_eq!(super::ret_value(ret, "_is_from_single_value_line").unwrap(), v!(false));
        let ret = fn_of(&def, "_is_from_single_value_line")(&recs, &[v!(false)], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        assert_eq!(super::ret_value(ret, "_is_from_single_value_line").unwrap(), v!(false));
    }

    #[tokio::test]
    async fn test_uom_product_uom_ids_domain_from_the_context() {
        let env = test_env();
        let recs = env.model("uom.uom").browse(vec![Id::Db(1)]);

        // both context keys present: an OR of the two conditions — the legacy
        // form of `Domain.OR([a, b])` is the prefix `['|', a, b]`
        let with_both = recs.with_context(vals! {"product_id": 7, "product_ids": v!([7, 8])});
        let ret = uom_uom::domain_product_uoms(&with_both, &[], &Object::new(), &mut no_ctx())
            .await
            .unwrap();
        assert_eq!(
            super::ret_value(ret, "_domain_product_uoms").unwrap(),
            v!(["|", v!(["product_id", "=", 7]), v!(["product_id", "in", v!([7, 8])])])
        );

        // only product_ids
        let with_ids = recs.with_context(vals! {"product_ids": v!([7, 8])});
        let ret = uom_uom::domain_product_uoms(&with_ids, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(
            super::ret_value(ret, "_domain_product_uoms").unwrap(),
            v!([v!(["product_id", "in", v!([7, 8])])])
        );

        // no context key: Domain.TRUE — the `(1, '=', 1)` legacy leaf
        let ret = uom_uom::domain_product_uoms(&recs, &[], &Object::new(), &mut no_ctx()).await.unwrap();
        assert_eq!(super::ret_value(ret, "_domain_product_uoms").unwrap(), v!([v!([1, "=", 1])]));
    }

    #[tokio::test]
    async fn test_company_default_pricelist_vals() {
        let mut registry = Registry::init("company_vals_test", Vec::new());
        let def = res_company::ResCompany;
        let class = ModelClass::new("res.company", def.meta());
        let mut fields = bare_fields();
        // the currency_id the company carries (the base one defines it)
        fields.push(FieldDef::many2one("currency_id", "res.currency"));
        fields.extend(def.fields());
        install_class(&mut registry, class, "res.company", fields, def.methods());
        let currency_class = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        install_class(&mut registry, currency_class, "res.currency", bare_fields(), Vec::new());
        let env = Environment::null_cursor(Arc::new(registry));
        let company = env.model("res.company").browse(vec![Id::Db(1)]);
        company.update_cache(vals! {"currency_id": 3}, false).await.unwrap();

        let ret = fn_of(&res_company::ResCompany, "_get_default_pricelist_vals")(
            &company,
            &[],
            &Object::new(),
            &mut no_ctx(),
        )
        .await
        .unwrap();
        assert_eq!(
            super::ret_value(ret, "_get_default_pricelist_vals").unwrap(),
            vals! {"name": "Default", "currency_id": 3, "company_id": 1, "sequence": 10}.into()
        );
    }
}
