//! Port of `odoo/addons/product/models/product_catalog_line_mixin.py` (unit
//! product-mdl-ir_attachment): `ProductCatalogLineMixin` (abstract
//! `product.catalog.line.mixin`).
//!
//! The mixin is overridden by the catalog line models of the documents using
//! it (sale.order.line, purchase.order.line, ...): every `self._get_*` /
//! `line._*` call goes through the method chain (`recs.call`), and the
//! `parent_record` parameter crosses the dynamic calls as the object
//! `{"model": <name>, "ids": [...]}` (see the module docs of the unit entry).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{py_f64, rec_ids_value, records_of_parent_value, ret_object, ret_records, ret_string, ret_value};

/// `class ProductCatalogLineMixin(models.AbstractModel)`
/// (product_catalog_line_mixin.py:6).
pub struct ProductCatalogLineMixin;

impl ModelDef for ProductCatalogLineMixin {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.catalog.line.mixin") // _name
            .description("Product Catalog Line Mixin") // _description
            .abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::many2one("product_id", "product.product")]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_product_catalog_lines_data", _get_product_catalog_lines_data),
            Method::new("_consider_in_catalog", _consider_in_catalog),
            // @api.model
            Method::new("_get_quantity_field", _get_quantity_field).model(),
            // @api.model
            Method::new("_get_product_uom_field", _get_product_uom_field).model(),
            Method::new("_get_product_uom", _get_product_uom),
            Method::new("_update_catalog_quantity", _update_catalog_quantity),
            Method::new("_get_catalog_unit_price", _get_catalog_unit_price),
            Method::new("_can_be_unlinked_from_catalog", _can_be_unlinked_from_catalog),
        ]
    }
}

method! {
    /// `_get_product_catalog_lines_data(self, parent_record, **kwargs)`
    /// (product_catalog_line_mixin.py:12): compute the additional product data
    /// according to the existing line details.
    ///
    /// Note: Self can be a multi-records recordset, all sharing the same product.
    pub async fn _get_product_catalog_lines_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let parent_record: Value = p.get("parent_record", Value::Null)?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        let parent = records_of_parent_value(recs, &parent_record)?;
        recs.recs("product_id").await?.ensure_one()?;
        let quantity_field = ret_string(
            recs.call("_get_quantity_field", &[], &Object::new()).await?,
            "_get_quantity_field",
        )?;
        let catalog_uom = ret_records(recs.call("_get_product_uom", &[], &Object::new()).await?, "_get_product_uom")?;
        let product = recs.recs("product_id").await?;

        // lines_data = {
        //     **parent_record._get_product_catalog_uom_data(self.product_id, uom=catalog_uom),
        //     "readOnly": parent_record._is_readonly() or len(self) > 1,
        //     "quantity": sum(self.mapped(lambda line: line._get_product_uom()._compute_quantity(
        //         qty=line[quantity_field], to_unit=catalog_uom)))}
        let mut kwargs_with_uom = extra_kwargs.clone();
        kwargs_with_uom.insert("uom".to_string(), rec_ids_value(&catalog_uom)?);
        let mut lines_data = ret_object(
            parent.call("_get_product_catalog_uom_data", &[rec_ids_value(&product)?], &kwargs_with_uom).await?,
            "_get_product_catalog_uom_data",
        )?;
        let parent_readonly = ret_value(parent.call("_is_readonly", &[], &Object::new()).await?, "_is_readonly")?;
        lines_data.insert("readOnly".to_string(), Value::from(parent_readonly.is_truthy() || recs.len() > 1));
        let mut quantity = 0.0;
        for line in recs.iter() {
            let line_uom = ret_records(line.call("_get_product_uom", &[], &Object::new()).await?, "_get_product_uom")?;
            let converted = ret_value(
                line_uom
                    .call(
                        "_compute_quantity",
                        &[],
                        &vals! {
                            "qty": py_f64(&line.get(&quantity_field).await?, "line[quantity_field]")?,
                            "to_unit": rec_ids_value(&catalog_uom)?,
                        },
                    )
                    .await?,
                "uom.uom._compute_quantity",
            )?;
            quantity += py_f64(&converted, "uom.uom._compute_quantity")?;
        }
        lines_data.insert("quantity".to_string(), Value::from(quantity));
        if ret_value(parent.call("_show_prices", &[], &Object::new()).await?, "_show_prices")?.is_truthy() {
            let price = ret_value(
                recs.call("_get_catalog_unit_price", &[], &forward_parent(&extra_kwargs, &parent_record)?).await?,
                "_get_catalog_unit_price",
            )?;
            lines_data.insert("price".to_string(), price);
        }
        Ok(Ret::Value(Value::Object(lines_data)))
    }
}

method! {
    /// `_consider_in_catalog(self, parent_record, **kwargs)`
    /// (product_catalog_line_mixin.py:37): determine whether the current line
    /// has to be considered in the catalog quantities.
    pub async fn _consider_in_catalog(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _parent_record: Value = p.get("parent_record", Value::Null)?;
        let (_, _extra_kwargs) = p.remaining();
        p.done()?;
        recs.ensure_one()?;
        let product = recs.recs("product_id").await?;
        // Python: `return self.product_id and self.product_id.type != "combo"`
        let in_catalog = !product.is_empty() && product.get("type").await?.as_str() != Some("combo");
        Ok(Ret::Value(Value::from(in_catalog)))
    }
}

method! {
    /// `_get_quantity_field(self)` (product_catalog_line_mixin.py:43),
    /// `@api.model`: determine the field used to store the quantity on the
    /// catalog lines.
    ///
    /// Must be overridden in inheriting models.
    ///
    /// Note: this field is also the one used to update catalog quantities.
    pub async fn _get_quantity_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Err(OdooError::internal("NotImplementedError"))
    }
}

method! {
    /// `_get_product_uom_field(self)` (product_catalog_line_mixin.py:53),
    /// `@api.model`: determine the field used to store the unit of measure on
    /// the catalog lines.
    ///
    /// Must be overridden in inheriting models.
    ///
    /// Note: this field is also the one used to update the catalog unit of measure.
    pub async fn _get_product_uom_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Err(OdooError::internal("NotImplementedError"))
    }
}

method! {
    /// `_get_product_uom(self)` (product_catalog_line_mixin.py:62): determine
    /// the uom used to display (and compute) quantities in the catalog.
    ///
    /// Note: Self can be a multi-records recordset.
    pub async fn _get_product_uom(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let uom_field = ret_string(
            recs.call("_get_product_uom_field", &[], &Object::new()).await?,
            "_get_product_uom_field",
        )?;
        let uoms = recs.recs(&uom_field).await?;
        if uoms.len() == 1 {
            return Ok(uoms.into());
        }
        Ok(recs.recs("product_id").await?.recs("uom_id").await?.into())
    }
}

method! {
    /// `_update_catalog_quantity(self, quantity, uom, **kwargs)`
    /// (product_catalog_line_mixin.py:74): update the quantity (and uom) of
    /// the given line.
    ///
    /// The Python annotation declares `-> float` but the body returns `None`;
    /// the port keeps the `None`.
    pub async fn _update_catalog_quantity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(quantity): Option<f64> = p.opt("quantity")? else {
            return Err(OdooError::internal(
                "_update_catalog_quantity() missing 1 required positional argument: 'quantity'",
            ));
        };
        let Some(uom_value): Option<Value> = p.opt("uom")? else {
            return Err(OdooError::internal(
                "_update_catalog_quantity() missing 1 required positional argument: 'uom'",
            ));
        };
        let (_, _extra_kwargs) = p.remaining();
        p.done()?;
        recs.ensure_one()?;
        let uom = recs.model("uom.uom").browse(
            super::db_ids_of_value(&uom_value).into_iter().map(odoo_orm::identifiers::Id::Db).collect::<Vec<_>>(),
        );
        let quantity_field = ret_string(
            recs.call("_get_quantity_field", &[], &Object::new()).await?,
            "_get_quantity_field",
        )?;
        let mut write_vals = Object::new();
        write_vals.insert(quantity_field, Value::from(quantity));
        let uom_field = ret_string(
            recs.call("_get_product_uom_field", &[], &Object::new()).await?,
            "_get_product_uom_field",
        )?;
        if uom.id()? != recs.recs(&uom_field).await?.id()? {
            write_vals.insert(uom_field, uom.id()?.to_value());
        }
        recs.call("write", &[Value::Object(write_vals)], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_catalog_unit_price(self, parent_record, **kwargs)`
    /// (product_catalog_line_mixin.py:86): compute the product unit price in
    /// the catalog.
    ///
    /// Note: Self can be a multi-records recordset.
    pub async fn _get_catalog_unit_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let parent_record: Value = p.get("parent_record", Value::Null)?;
        let (_, extra_kwargs) = p.remaining();
        p.done()?;
        let parent = records_of_parent_value(recs, &parent_record)?;
        let product = recs.recs("product_id").await?;
        product.ensure_one()?;
        let catalog_uom = ret_records(recs.call("_get_product_uom", &[], &Object::new()).await?, "_get_product_uom")?;
        let mut kwargs_with_uom = extra_kwargs.clone();
        kwargs_with_uom.insert("uom".to_string(), rec_ids_value(&catalog_uom)?);
        // Python: `parent_record._get_product_catalog_default_unit_price(product, uom=...)`
        let price = ret_value(
            parent
                .call("_get_product_catalog_default_unit_price", &[rec_ids_value(&product)?], &kwargs_with_uom)
                .await?,
            "_get_product_catalog_default_unit_price",
        )?;
        Ok(Ret::Value(price))
    }
}

method! {
    /// `_can_be_unlinked_from_catalog(self)` (product_catalog_line_mixin.py:97):
    /// determine whether the current line can be deleted (if its quantity
    /// becomes zero).
    pub async fn _can_be_unlinked_from_catalog(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!(true)))
    }
}

/// The kwargs of a call that forwards `parent_record` next to the caller's own
/// kwargs (Python: `line.method(parent_record=self, **kwargs)` — the explicit
/// keyword wins).
pub(crate) fn forward_parent(extra_kwargs: &Object, parent_record: &Value) -> OdooResult<Object> {
    let mut kwargs = extra_kwargs.clone();
    kwargs.insert("parent_record".to_string(), parent_record.clone());
    Ok(kwargs)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::MethodFn;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    use super::*;

    /// The `MethodFn` of a registered method of the mixin.
    fn fn_of(name: &str) -> MethodFn {
        ProductCatalogLineMixin.methods().into_iter().find(|m| m.name == name).unwrap().func
    }

    /// The meta, fields and methods of the mixin match the Python file.
    #[test]
    fn test_meta_fields_and_methods_match_the_python_definitions() {
        let def = ProductCatalogLineMixin;
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("product.catalog.line.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Product Catalog Line Mixin"));
        assert!(meta.abstract_);

        let fields = def.fields();
        assert_eq!(fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["product_id"]);
        assert_eq!(fields[0].args.comodel(), Some("product.product"));

        let methods = def.methods();
        assert_eq!(
            methods.iter().map(|m| m.name).collect::<Vec<_>>(),
            vec![
                "_get_product_catalog_lines_data",
                "_consider_in_catalog",
                "_get_quantity_field",
                "_get_product_uom_field",
                "_get_product_uom",
                "_update_catalog_quantity",
                "_get_catalog_unit_price",
                "_can_be_unlinked_from_catalog",
            ]
        );
        for name in ["_get_quantity_field", "_get_product_uom_field"] {
            let method = methods.iter().find(|m| m.name == name).unwrap();
            assert!(method.flags.model, "{name} is @api.model");
        }
    }

    /// A registry with the mixin (and `uom.uom`, `product.product`) on the
    /// null cursor.
    fn test_env() -> Environment {
        let mut registry = Registry::init("product_catalog_line_mixin_test", Vec::new());
        let mut class = ModelClass::new("product.catalog.line.mixin", ProductCatalogLineMixin.meta());
        let mut fields = vec![FieldDef::id()];
        fields.extend(ProductCatalogLineMixin.fields());
        for field in fields {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("product.catalog.line.mixin", &name);
            class.fields.insert(name, field);
        }
        registry.set_model("product.catalog.line.mixin", Arc::new(class));
        for model in ["product.product", "uom.uom"] {
            let mut class = ModelClass::new(model, ModelMeta::new(model));
            for field in [FieldDef::id(), FieldDef::many2one("uom_id", "uom.uom")] {
                let name = field.name.clone();
                let mut field = field;
                field.setup_attrs(model, &name);
                class.fields.insert(name, field);
            }
            registry.set_model(model, Arc::new(class));
        }
        Environment::null_cursor(Arc::new(registry))
    }

    #[tokio::test]
    async fn test_get_quantity_field_is_not_implemented() {
        let env = test_env();
        let recs = env.model("product.catalog.line.mixin");
        let err = fn_of("_get_quantity_field")(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
            .await
            .unwrap_err();
        assert_eq!(format!("{err}"), "NotImplementedError");
    }

    #[tokio::test]
    async fn test_get_product_uom_field_is_not_implemented() {
        let env = test_env();
        let recs = env.model("product.catalog.line.mixin");
        let err = fn_of("_get_product_uom_field")(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
            .await
            .unwrap_err();
        assert_eq!(format!("{err}"), "NotImplementedError");
    }

    #[tokio::test]
    async fn test_can_be_unlinked_from_catalog_is_true() {
        let env = test_env();
        let recs = env.model("product.catalog.line.mixin").browse(vec![Id::Db(1)]);
        let can = ret_value(
            fn_of("_can_be_unlinked_from_catalog")(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
                .await
                .unwrap(),
            "_can_be_unlinked_from_catalog",
        )
        .unwrap();
        assert!(can.is_truthy());
    }

    #[tokio::test]
    async fn test_update_catalog_quantity_requires_arguments() {
        let env = test_env();
        let recs = env.model("product.catalog.line.mixin").browse(vec![Id::Db(1)]);
        let err = fn_of("_update_catalog_quantity")(&recs, &[], &Object::new(), &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0))
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("missing 1 required positional argument: 'quantity'"), "{err}");
    }

    #[tokio::test]
    async fn test_consider_in_catalog_rejects_combo_products() {
        let env = test_env();
        // no product at all: falsy self.product_id is not in the catalog
        let recs = env.model("product.catalog.line.mixin").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"product_id": false}, false).await.unwrap();
        let consider = ret_value(
            fn_of("_consider_in_catalog")(
                &recs,
                &[],
                &vals! {"parent_record": vals! {"model": "sale.order", "ids": v!([1])}},
                &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0),
            )
            .await
            .unwrap(),
            "_consider_in_catalog",
        )
        .unwrap();
        assert!(!consider.is_truthy());
    }
}
