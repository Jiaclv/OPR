//! Port of `odoo/addons/product/models/product_template.py` lines 1785-1900
//! (unit product-mdl-product_template_2): the placeholder filenames, the
//! product configurator entry point, the empty-list help, the import
//! templates, the service-tracking blacklist, the uom helpers and the demo
//! data setup of `ProductTemplate`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::shared::{id_or_false, rec_ids_value, ret_bool, ret_records, ret_value};

method! {
    /// `_get_placeholder_filename(self, field)` (product_template.py:1785).
    pub(crate) async fn _get_placeholder_filename(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        p.done()?;
        // Python: `image_fields = ['image_%s' % size for size in [1920, 1024, 512, 256, 128]]`
        let image_fields = ["image_1920", "image_1024", "image_512", "image_256", "image_128"];
        if image_fields.contains(&field.as_str()) {
            // Python: `return self._get_product_placeholder_filename()`
            return Ok(ret_value(
                recs.call("_get_product_placeholder_filename", &[], &Object::new()).await?,
                "_get_product_placeholder_filename",
            )?
            .into());
        }
        // Python: `return super()._get_placeholder_filename(field)`
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_product_placeholder_filename(self)` (product_template.py:1791).
    pub(crate) async fn _get_product_placeholder_filename(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!("product/static/img/placeholder_thumbnail.png")))
    }
}

method! {
    /// `get_single_product_variant(self)` (product_template.py:1794): method
    /// used by the product configurator to check if the product is
    /// configurable or not.
    ///
    /// We need to open the product configurator if the product:
    /// - is configurable (see has_configurable_attributes)
    /// - has optional products (method is extended in sale to return optional
    ///   products info)
    ///
    /// Note: self.ensure_one()
    pub(crate) async fn get_single_product_variant(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `if self.product_variant_count == 1 and not self.has_configurable_attributes:`
        let single = recs.get("product_variant_count").await?.py_eq(&Value::Int(1))
            && !recs.get("has_configurable_attributes").await?.is_truthy();
        if single {
            // Python: `return {'product_id': self.product_variant_id.id,
            //          'product_name': self.product_variant_id.display_name}`
            let variant = recs.recs("product_variant_id").await?;
            return Ok(Ret::Value(vals! {
                "product_id": id_or_false(&variant)?,
                "product_name": variant.get("display_name").await?,
            }.into()));
        }
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `get_empty_list_help(self, help_message)` (product_template.py:1812),
    /// `@api.model`.
    pub(crate) async fn get_empty_list_help(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self = self.with_context(empty_list_help_document_name=_("product"))`
        let recs = recs.with_context(vals! {"empty_list_help_document_name": "product"});
        // Python: `return super().get_empty_list_help(help_message)`
        cx.call_super(&recs, args, kwargs).await
    }
}

method! {
    /// `get_import_templates(self)` (product_template.py:1819), `@api.model`.
    pub(crate) async fn get_import_templates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!([v!({
            "label": "Template for Products",
            "template": "/product/static/xls/products_import_template.xlsx",
        })])))
    }
}

method! {
    /// `_service_tracking_blacklist(self)` (product_template.py:1855),
    /// `@api.model`: service tracking field is used to distinguish some
    /// specific categories of products. Those products shouldn't be displayed
    /// or used in unrelated applications. This method returns a domain
    /// targeting all those specific products (events, courses, ...).
    pub(crate) async fn _service_tracking_blacklist(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_has_multiple_uoms(self)` (product_template.py:1862).
    pub(crate) async fn _has_multiple_uoms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.type == 'combo': return False`
        if recs.get("type").await?.py_eq(&Value::from("combo")) {
            return Ok(Ret::Value(v!(false)));
        }
        // Python: `return len(self._get_available_uoms()) > 1`
        let uoms = ret_records(
            recs.call("_get_available_uoms", &[], &Object::new()).await?,
            &recs.model("uom.uom"),
            "_get_available_uoms",
        )?;
        Ok(Ret::Value(Value::from(uoms.len() > 1)))
    }
}

method! {
    /// `_get_available_uoms(self)` (product_template.py:1867).
    pub(crate) async fn _get_available_uoms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self: return self.env['uom.uom']`
        if recs.is_empty() {
            return Ok(Ret::Records(recs.model("uom.uom").browse(())));
        }
        recs.ensure_one()?;
        // Python: `if not self.env['res.groups']._is_feature_enabled('uom.group_uom'):`
        let enabled = ret_bool(
            recs.model("res.groups")
                .call("_is_feature_enabled", &[v!("uom.group_uom")], &Object::new())
                .await?,
            "res.groups._is_feature_enabled",
        )?;
        if !enabled {
            // Multi-uom disabled, only main product uom matters.
            // Python: `return self.uom_id`
            return Ok(Ret::Records(recs.recs("uom_id").await?));
        }
        // Python: `return self.uom_id | self.uom_ids`
        let uoms = recs.recs("uom_id").await?.union_one(&recs.recs("uom_ids").await?)?;
        Ok(Ret::Records(uoms))
    }
}

method! {
    /// `_get_main_uom(self)` (product_template.py:1876): return the default
    /// uom configured on the product.
    ///
    /// - returns: the main uom of the product
    pub(crate) async fn _get_main_uom(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.uom_id`
        Ok(Ret::Records(recs.recs("uom_id").await?))
    }
}

method! {
    /// `_demo_configure_variants(self)` (product_template.py:1889),
    /// `@api.model`: the demo data setup of the acoustic bloc screens
    /// template and its second variant.
    pub(crate) async fn _demo_configure_variants(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `acoustic_bloc_screens = self.env.ref(
        //          'product.product_template_acoustic_bloc_screens', raise_if_not_found=False)`
        let acoustic_bloc_screens = recs
            .env()
            .ref_("product.product_template_acoustic_bloc_screens", false)
            .await?;
        if let Some(acoustic_bloc_screens) = acoustic_bloc_screens {
            let variants = acoustic_bloc_screens.recs("product_variant_ids").await?;
            // Python: `acoustic_bloc_screens.product_variant_ids[0].default_code = 'FURN_6666'`
            variants.slice(0, Some(1)).set("default_code", v!("FURN_6666")).await?;
            // Python: `acoustic_bloc_screens.product_variant_ids[1].default_code = 'FURN_6667'`
            let second_variant = variants.slice(1, Some(2));
            second_variant.set("default_code", v!("FURN_6667")).await?;
            // Python: `self.env['ir.model.data']._update_xmlids([{
            //          'xml_id': 'product.product_product_25',
            //          'record': acoustic_bloc_screens.product_variant_ids[1],
            //          'noupdate': True}])`
            recs.model("ir.model.data")
                .call(
                    "_update_xmlids",
                    &[v!([vals! {
                        "xml_id": "product.product_product_25",
                        "record": rec_ids_value(&second_variant)?,
                        "noupdate": true,
                    }])],
                    &Object::new(),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}
