//! Port of `odoo/addons/product/models: ir_attachment.py (26),
//! product_attribute.py (169), product_attribute_custom_value.py (30),
//! product_attribute_value.py (180), product_base_unit.py (13),
//! product_catalog_line_mixin.py (100), product_catalog_mixin.py (252),
//! product_category.py (130), product_combo.py (84), product_combo_item.py
//! (34), product_document.py (75)` (unit product-mdl-ir_attachment).
//!
//! One submodule per Python file under `ir_attachment/`, each holding the
//! `ModelDef` of its classes and the bodies of their methods:
//! `ir_attachment` (the `ir.attachment` extension creating product documents),
//! `product_attribute` (`product.attribute`), `product_attribute_custom_value`
//! (`product.attribute.custom.value`), `product_attribute_value`
//! (`product.attribute.value`), `product_base_unit` (`product.base.unit`),
//! `product_catalog_line_mixin` (abstract `product.catalog.line.mixin`),
//! `product_catalog_mixin` (abstract `product.catalog.mixin`),
//! `product_category` (`product.category`), `product_combo`
//! (`product.combo`), `product_combo_item` (`product.combo.item`) and
//! `product_document` (`product.document`).
//!
//! The methods of the two catalog mixins are overridden by the documents that
//! use them (sale.order, purchase.order, ...), so every `self._get_*` /
//! `line._*` call goes through the method chain (`recs.call`), like the Python
//! virtual dispatch. Recordsets travel the dynamic calls as ids; the two
//! parameters whose comodel is not fixed by the mixin (`parent_record` and
//! `catalog_line`) cross as the object `{"model": <name>, "ids": [...]}`,
//! which the receivers browse back on (see `parent_record_value` /
//! `records_of_parent_value`).

#[path = "ir_attachment/ir_attachment.rs"]
pub mod ir_attachment_ext;
#[path = "ir_attachment/product_attribute.rs"]
pub mod product_attribute;
#[path = "ir_attachment/product_attribute_custom_value.rs"]
pub mod product_attribute_custom_value;
#[path = "ir_attachment/product_attribute_value.rs"]
pub mod product_attribute_value;
#[path = "ir_attachment/product_base_unit.rs"]
pub mod product_base_unit;
#[path = "ir_attachment/product_catalog_line_mixin.rs"]
pub mod product_catalog_line_mixin;
#[path = "ir_attachment/product_catalog_mixin.rs"]
pub mod product_catalog_mixin;
#[path = "ir_attachment/product_category.rs"]
pub mod product_category;
#[path = "ir_attachment/product_combo.rs"]
pub mod product_combo;
#[path = "ir_attachment/product_combo_item.rs"]
pub mod product_combo_item;
#[path = "ir_attachment/product_document.rs"]
pub mod product_document;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Shared helpers: the dynamic-call plumbing (a recordset travels through a
// dynamic call as its ids, contract §13; the receiver browses them on the
// model it knows).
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

/// The `String` a dynamic call returned (Python: a `str` result).
pub(crate) fn ret_string(ret: Ret, what: &str) -> OdooResult<String> {
    match ret_value(ret, what)? {
        Value::Str(text) => Ok(text),
        value => Err(OdooError::internal(format!(
            "{what} did not return a string, got {}",
            value.py_repr()
        ))),
    }
}

/// `float(value)`: the f64 of a number value (Python raises `TypeError` on
/// the other shapes; `Value::to_f64` gives `None`).
pub(crate) fn py_f64(value: &Value, what: &str) -> OdooResult<f64> {
    value.to_f64().ok_or_else(|| {
        OdooError::internal(format!("{what} is not a number, got {}", value.py_repr()))
    })
}

/// The `Value` a recordset parameter crosses a dynamic call with when its
/// comodel is not fixed by the mixin (`parent_record`, `catalog_line`): the
/// object `{"model": <name>, "ids": [ids]}` (Python passes the recordset
/// itself); an empty recordset gives `False`.
pub(crate) fn parent_record_value(recs: &Records) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(vals! {
        "model": recs.model_name(),
        "ids": rec_ids_value(recs)?,
    }.into())
}

/// The recordset a `parent_record_value` stands for, browsed on the model the
/// value names (`None`/`False` gives the empty recordset of ``fallback``,
/// like the falsy Python recordset).
pub(crate) fn records_of_parent_value(recs: &Records, value: &Value) -> OdooResult<Records> {
    let Some(object) = value.as_object() else {
        return Ok(recs.browse(()));
    };
    let Some(model) = object.get("model").and_then(Value::as_str) else {
        return Ok(recs.browse(()));
    };
    let ids = db_ids_of_value(object.get("ids").unwrap_or(&Value::Null));
    Ok(recs.env().model(model).browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>()))
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(ir_attachment_ext::IrAttachment),
        Arc::new(product_attribute::ProductAttribute),
        Arc::new(product_attribute_custom_value::ProductAttributeCustomValue),
        Arc::new(product_attribute_value::ProductAttributeValue),
        Arc::new(product_base_unit::ProductBaseUnit),
        Arc::new(product_catalog_line_mixin::ProductCatalogLineMixin),
        Arc::new(product_catalog_mixin::ProductCatalogMixin),
        Arc::new(product_category::ProductCategory),
        Arc::new(product_combo::ProductCombo),
        Arc::new(product_combo_item::ProductComboItem),
        Arc::new(product_document::ProductDocument),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_eleven_classes_in_python_file_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                // ir_attachment.py: the `ir.attachment` extension has no _name
                None,
                Some("product.attribute".to_string()),
                Some("product.attribute.custom.value".to_string()),
                Some("product.attribute.value".to_string()),
                Some("product.base.unit".to_string()),
                Some("product.catalog.line.mixin".to_string()),
                Some("product.catalog.mixin".to_string()),
                Some("product.category".to_string()),
                Some("product.combo".to_string()),
                Some("product.combo.item".to_string()),
                Some("product.document".to_string()),
            ]
        );
        // every class is ported by the addon `product`
        assert!(defs.iter().all(|def| def.module() == "product"));
    }

    #[test]
    fn test_recordset_values_round_trip() {
        let mut registry = odoo_orm::registry::Registry::init("product_unit_helpers", Vec::new());
        let mut partner = odoo_orm::model_class::ModelClass::new(
            "res.partner",
            odoo_orm::model_class::ModelMeta::new("res.partner"),
        );
        partner.fields.insert("id".to_string(), odoo_orm::fields::FieldDef::id());
        registry.set_model("res.partner", Arc::new(partner));
        let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry));
        let recs = env.model("res.partner");
        assert!(recs.is_empty());
        // an empty recordset crosses as the falsy value and comes back empty
        let value = parent_record_value(&recs).unwrap();
        assert_eq!(value, Value::Bool(false));
        assert!(records_of_parent_value(&recs, &value).unwrap().is_empty());
        // `records_of_parent_value` on a non-object value: the falsy recordset
        assert!(records_of_parent_value(&recs, &Value::Null).unwrap().is_empty());
    }
}
