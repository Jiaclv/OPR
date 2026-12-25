//! Port of `odoo/addons/product/models/product_template.py` lines 569-777
//! (unit product-mdl-product_template): the sales-price page compute, the
//! weight/length/volume unit helpers reading `ir.config_parameter`, the uom
//! and type onchanges, the combo constraints, the tooltip, the import
//! attribute values and the base unit computes of `ProductTemplate`.

use std::cmp::Ordering;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::shared::{ids_list, into_value, ret_bool, ret_records, ret_value};

method! {
    /// `_compute_show_sales_price_page(self)` (product_template.py:569),
    /// `@api.depends('sale_ok')`.
    pub(crate) async fn _compute_show_sales_price_page(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `pricelist_active = self.env.user._has_group('product.group_product_pricelist')`
        let pricelist_active = ret_bool(
            recs.env()
                .user()
                .call("_has_group", &[v!("product.group_product_pricelist")], &Object::new())
                .await?,
            "res.users._has_group",
        )?;
        for template in recs.iter() {
            // Python: `template.show_sales_price_page = pricelist_active and template.sale_ok`
            let sale_ok = template.get("sale_ok").await?;
            template.set("show_sales_price_page", pricelist_active && sale_ok.is_truthy()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_weight_uom_id_from_ir_config_parameter(self)`
    /// (product_template.py:575), `@api.model`: get the unit of measure to
    /// interpret the `weight` field. By default, we considerer that weights
    /// are expressed in kilograms. Users can configure to express them in
    /// pounds by adding an ir.config_parameter record with
    /// "product.product_weight_in_lbs" as key and "1" as value.
    pub(crate) async fn _get_weight_uom_id_from_ir_config_parameter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `product_weight_in_lbs_param = self.env['ir.config_parameter'].sudo().get_str('product.weight_in_lbs') or '0'`
        let param = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("product.weight_in_lbs")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let param = if param.is_truthy() { param.to_string() } else { "0".to_string() };
        if param == "1" {
            // Python: `return self.env.ref('uom.product_uom_lb')`
            let uom = recs
                .env()
                .ref_("uom.product_uom_lb", true)
                .await?
                .ok_or_else(|| OdooError::internal("env.ref('uom.product_uom_lb') returned no record"))?;
            Ok(Ret::Records(uom))
        } else {
            // Python: `return self.env.ref('uom.product_uom_kgm')`
            let uom = recs
                .env()
                .ref_("uom.product_uom_kgm", true)
                .await?
                .ok_or_else(|| OdooError::internal("env.ref('uom.product_uom_kgm') returned no record"))?;
            Ok(Ret::Records(uom))
        }
    }
}

method! {
    /// `_get_length_uom_id_from_ir_config_parameter(self)`
    /// (product_template.py:588), `@api.model`: get the unit of measure to
    /// interpret the `length`, 'width', 'height' field. By default, we
    /// considerer that length are expressed in millimeters. Users can
    /// configure to express them in feet by adding an ir.config_parameter
    /// record with "product.volume_in_cubic_feet" as key and "1" as value.
    pub(crate) async fn _get_length_uom_id_from_ir_config_parameter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `product_length_in_feet_param = self.env['ir.config_parameter'].sudo().get_str('product.volume_in_cubic_feet') or '0'`
        let param = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("product.volume_in_cubic_feet")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let param = if param.is_truthy() { param.to_string() } else { "0".to_string() };
        if param == "1" {
            // Python: `return self.env.ref('uom.product_uom_foot')`
            let uom = recs
                .env()
                .ref_("uom.product_uom_foot", true)
                .await?
                .ok_or_else(|| OdooError::internal("env.ref('uom.product_uom_foot') returned no record"))?;
            Ok(Ret::Records(uom))
        } else {
            // Python: `return self.env.ref('uom.product_uom_millimeter')`
            let uom = recs
                .env()
                .ref_("uom.product_uom_millimeter", true)
                .await?
                .ok_or_else(|| OdooError::internal("env.ref('uom.product_uom_millimeter') returned no record"))?;
            Ok(Ret::Records(uom))
        }
    }
}

method! {
    /// `_get_volume_uom_id_from_ir_config_parameter(self)`
    /// (product_template.py:601), `@api.model`: get the unit of measure to
    /// interpret the `volume` field. By default, we consider that volumes are
    /// expressed in cubic meters. Users can configure to express them in cubic
    /// feet by adding an ir.config_parameter record with
    /// "product.volume_in_cubic_feet" as key and "1" as value.
    pub(crate) async fn _get_volume_uom_id_from_ir_config_parameter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `product_length_in_feet_param = self.env['ir.config_parameter'].sudo().get_str('product.volume_in_cubic_feet') or '0'`
        let param = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("product.volume_in_cubic_feet")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?;
        let param = if param.is_truthy() { param.to_string() } else { "0".to_string() };
        if param == "1" {
            // Python: `return self.env.ref('uom.product_uom_cubic_foot')`
            let uom = recs
                .env()
                .ref_("uom.product_uom_cubic_foot", true)
                .await?
                .ok_or_else(|| OdooError::internal("env.ref('uom.product_uom_cubic_foot') returned no record"))?;
            Ok(Ret::Records(uom))
        } else {
            // Python: `return self.env.ref('uom.product_uom_cubic_meter')`
            let uom = recs
                .env()
                .ref_("uom.product_uom_cubic_meter", true)
                .await?
                .ok_or_else(|| OdooError::internal("env.ref('uom.product_uom_cubic_meter') returned no record"))?;
            Ok(Ret::Records(uom))
        }
    }
}

method! {
    /// `_get_weight_uom_name_from_ir_config_parameter(self)`
    /// (product_template.py:614), `@api.model`.
    pub(crate) async fn _get_weight_uom_name_from_ir_config_parameter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._get_weight_uom_id_from_ir_config_parameter().display_name`
        let uom = ret_records(
            recs.call("_get_weight_uom_id_from_ir_config_parameter", &[], &Object::new()).await?,
            recs,
            "_get_weight_uom_id_from_ir_config_parameter",
        )?;
        Ok(Ret::Value(uom.get("display_name").await?))
    }
}

method! {
    /// `_get_length_uom_name_from_ir_config_parameter(self)`
    /// (product_template.py:618), `@api.model`.
    pub(crate) async fn _get_length_uom_name_from_ir_config_parameter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._get_length_uom_id_from_ir_config_parameter().display_name`
        let uom = ret_records(
            recs.call("_get_length_uom_id_from_ir_config_parameter", &[], &Object::new()).await?,
            recs,
            "_get_length_uom_id_from_ir_config_parameter",
        )?;
        Ok(Ret::Value(uom.get("display_name").await?))
    }
}

method! {
    /// `_get_volume_uom_name_from_ir_config_parameter(self)`
    /// (product_template.py:622), `@api.model`.
    pub(crate) async fn _get_volume_uom_name_from_ir_config_parameter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._get_volume_uom_id_from_ir_config_parameter().display_name`
        let uom = ret_records(
            recs.call("_get_volume_uom_id_from_ir_config_parameter", &[], &Object::new()).await?,
            recs,
            "_get_volume_uom_id_from_ir_config_parameter",
        )?;
        Ok(Ret::Value(uom.get("display_name").await?))
    }
}

method! {
    /// `_compute_weight_uom_name(self)` (product_template.py:626),
    /// `@api.depends('type')`.
    pub(crate) async fn _compute_weight_uom_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.weight_uom_name = self._get_weight_uom_name_from_ir_config_parameter()`
        let name = ret_value(
            recs.call("_get_weight_uom_name_from_ir_config_parameter", &[], &Object::new()).await?,
            "_get_weight_uom_name_from_ir_config_parameter",
        )?;
        recs.set("weight_uom_name", name).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_volume_uom_name(self)` (product_template.py:630),
    /// `@api.depends('type')`.
    pub(crate) async fn _compute_volume_uom_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.volume_uom_name = self._get_volume_uom_name_from_ir_config_parameter()`
        let name = ret_value(
            recs.call("_get_volume_uom_name_from_ir_config_parameter", &[], &Object::new()).await?,
            "_get_volume_uom_name_from_ir_config_parameter",
        )?;
        recs.set("volume_uom_name", name).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_variant_count(self)` (product_template.py:634),
    /// `@api.depends('product_variant_ids.product_tmpl_id')`.
    pub(crate) async fn _compute_product_variant_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.product_variant_count = len(template.product_variant_ids)`
            let variants = template.recs("product_variant_ids").await?;
            template.set("product_variant_count", variants.len() as i64).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_standard_price(self)` (product_template.py:639),
    /// `@api.onchange('standard_price')`.
    pub(crate) async fn _onchange_standard_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.get("standard_price").await?.py_cmp(&Value::from(0.0f64)) == Some(Ordering::Less) {
            // Python: `raise ValidationError(_("The cost of a product can't be negative."))`
            return Err(OdooError::validation("The cost of a product can't be negative."));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_default_code(self)` (product_template.py:644),
    /// `@api.onchange('default_code')`.
    pub(crate) async fn _onchange_default_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let default_code = recs.get("default_code").await?;
        if !default_code.is_truthy() {
            return Ok(Ret::None);
        }
        // Python: `domain = [('default_code', '=', self.default_code)]`
        let mut domain = vec![Value::from_vec(vec![
            Value::from("default_code"),
            Value::from("="),
            default_code.clone(),
        ])];
        // Python: `if self.id.origin: domain.append(('id', '!=', self.id.origin))`
        if let Some(origin) = recs.id()?.origin() {
            domain.push(Value::from_vec(vec![Value::from("id"), Value::from("!="), Value::from(origin)]));
        }
        // Python: `if self.env['product.template'].search_count(domain, limit=1):`
        if recs.model("product.template").search_count(&Value::from_vec(domain), Some(1)).await? != 0 {
            // Python: `return {'warning': {'title': _("Note:"), 'message': _("The Internal
            //          Reference '%s' already exists.", self.default_code),}}`
            let mut message = Object::new();
            message.insert("title".to_string(), v!("Note:"));
            message.insert(
                "message".to_string(),
                Value::from(format!(
                    "The Internal Reference '{}' already exists.",
                    default_code.to_string()
                )),
            );
            let mut result = Object::new();
            result.insert("warning".to_string(), Value::Object(message));
            return Ok(Ret::Value(Value::Object(result)));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_default_code(self)` (product_template.py:659),
    /// `@api.depends('product_variant_ids.default_code')`.
    pub(crate) async fn _compute_default_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `for template in self.filtered(lambda template: len(template.product_variant_ids) == 1):`
        let single_variant = recs
            .filtered(|template| {
                Box::pin(async move {
                    let variants = template.recs("product_variant_ids").await?;
                    Ok(variants.len() == 1)
                })
            })
            .await?;
        for template in single_variant.iter() {
            // Python: `template.default_code = template.product_variant_ids.default_code`
            let variants = template.recs("product_variant_ids").await?;
            let default_code = variants.get("default_code").await?;
            template.set("default_code", default_code).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_default_code(self)` (product_template.py:663).
    pub(crate) async fn _set_default_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let variants = template.recs("product_variant_ids").await?;
            if variants.len() == 1 {
                // Python: `template.product_variant_ids.default_code = template.default_code`
                let default_code = template.get("default_code").await?;
                variants.set("default_code", default_code).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_product_tooltip(self)` (product_template.py:669),
    /// `@api.depends('type')`.
    pub(crate) async fn _compute_product_tooltip(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.product_tooltip = False`
        recs.set("product_tooltip", false).await?;
        for template in recs.iter() {
            // Python: `template.product_tooltip = template._prepare_tooltip()`
            let tooltip = into_value(template.call("_prepare_tooltip", &[], &Object::new()).await?);
            template.set("product_tooltip", tooltip).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_prepare_tooltip(self)` (product_template.py:674).
    pub(crate) async fn _prepare_tooltip(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `tooltip = ""; if self.type == 'combo': tooltip = _("Combos allow to choose
        //          one product amongst a selection of choices per category.")`
        let mut tooltip = String::new();
        if recs.get("type").await?.py_eq(&Value::from("combo")) {
            tooltip = "Combos allow to choose one product amongst a selection of choices per category.".to_string();
        }
        Ok(Ret::Value(Value::from(tooltip)))
    }
}

method! {
    /// `_onchange_type(self)` (product_template.py:684), `@api.onchange('type')`.
    pub(crate) async fn _onchange_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.get("type").await?.py_eq(&Value::from("combo")) {
            // Python: `if self.attribute_line_ids: raise UserError(_("Combo products can't have attributes."))`
            let lines = recs.recs("attribute_line_ids").await?;
            if !lines.is_empty() {
                return Err(OdooError::user("Combo products can't have attributes."));
            }
            // Python: `combo_items = self.env['product.combo.item'].sudo().search([
            //          ('product_id', 'in', self.product_variant_ids.ids)])`
            let variants_ids = ids_list(&recs.recs("product_variant_ids").await?)?;
            let domain = Value::from_vec(vec![Value::from_vec(vec![
                Value::from("product_id"),
                Value::from("in"),
                variants_ids,
            ])]);
            let combo_items = ret_records(
                recs.model("product.combo.item")
                    .sudo(true)
                    .call("search", &[domain], &Object::new())
                    .await?,
                &recs.model("product.combo.item"),
                "product.combo.item.search",
            )?;
            if !combo_items.is_empty() {
                // Python: `raise UserError(_("This product is part of a combo, so its type
                //          can't be changed to \"combo\"."))`
                return Err(OdooError::user(
                    "This product is part of a combo, so its type can't be changed to \"combo\".",
                ));
            }
            // Python: `self.purchase_ok = False`
            recs.set("purchase_ok", false).await?;
        }
        // Python: `return {}`
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

method! {
    /// `_onchange_uom_id(self)` (product_template.py:699), `@api.onchange('uom_id')`.
    pub(crate) async fn _onchange_uom_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let origin_uom = recs.origin().recs("uom_id").await?;
        let current_uom = recs.recs("uom_id").await?;
        // Python: `not self.with_context(active_test=False).product_variant_ids._trigger_uom_warning()`
        let variants = recs.with_context(vals! {"active_test": false}).recs("product_variant_ids").await?;
        let trigger = ret_bool(
            variants.call("_trigger_uom_warning", &[], &Object::new()).await?,
            "product.product._trigger_uom_warning",
        )?;
        // Python: `if self._origin.uom_id == self.uom_id or not ...: return`
        if origin_uom == current_uom || !trigger {
            return Ok(Ret::None);
        }
        // Python: `message = _('Changing the unit of measure for your product will apply a
        //          conversion 1 %(old_uom_name)s = 1 %(new_uom_name)s.\nAll existing records
        //          (Sales orders, Purchase orders, etc.) using this product will be updated by
        //          replacing the unit name.', old_uom_name=..., new_uom_name=...)`
        let old_uom_name = origin_uom.get("display_name").await?.to_string();
        let new_uom_name = current_uom.get("display_name").await?.to_string();
        let message = format!(
            "Changing the unit of measure for your product will apply a conversion 1 {old_uom_name} = \
             1 {new_uom_name}.\nAll existing records (Sales orders, Purchase orders, etc.) using \
             this product will be updated by replacing the unit name.",
        );
        // Python: `return {'warning': {'title': _('What to expect ?'), 'message': message,}}`
        let mut warning = Object::new();
        warning.insert("title".to_string(), v!("What to expect ?"));
        warning.insert("message".to_string(), Value::from(message));
        let mut result = Object::new();
        result.insert("warning".to_string(), Value::Object(warning));
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_check_combo_ids_not_empty(self)` (product_template.py:714),
    /// `@api.constrains('type', 'combo_ids')`.
    pub(crate) async fn _check_combo_ids_not_empty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `if template.type == 'combo' and not template.combo_ids:`
            let is_combo = template.get("type").await?.py_eq(&Value::from("combo"));
            let combos = template.recs("combo_ids").await?;
            if is_combo && combos.is_empty() {
                // Python: `raise ValidationError(_("A combo product must contain at least 1 combo choice."))`
                return Err(OdooError::validation(
                    "A combo product must contain at least 1 combo choice.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_sale_combo_ids(self)` (product_template.py:720),
    /// `@api.constrains('type', 'combo_ids', 'sale_ok')`.
    pub(crate) async fn _check_sale_combo_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let is_combo = template.get("type").await?.py_eq(&Value::from("combo"));
            let sale_ok = template.get("sale_ok").await?.is_truthy();
            if !(is_combo && sale_ok) {
                continue;
            }
            // Python: `any(not product.sale_ok for product in template.combo_ids.combo_item_ids.product_id)`
            let products = template
                .recs("combo_ids")
                .await?
                .recs("combo_item_ids")
                .await?
                .recs("product_id")
                .await?;
            let mut any_not_sale_ok = false;
            for product in products.iter() {
                if !product.get("sale_ok").await?.is_truthy() {
                    any_not_sale_ok = true;
                    break;
                }
            }
            if any_not_sale_ok {
                // Python: `raise ValidationError(_("A sellable combo product can only contain
                //          sellable products."))`
                return Err(OdooError::validation(
                    "A sellable combo product can only contain sellable products.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_related_fields_variant_template(self)` (product_template.py:733):
    /// return a list of fields present on template and variants models and
    /// that are related.
    pub(crate) async fn _get_related_fields_variant_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!(["barcode", "default_code", "standard_price", "volume", "weight", "product_properties"])))
    }
}

method! {
    /// `_compute_import_attribute_values(self)` (product_template.py:737).
    pub(crate) async fn _compute_import_attribute_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.import_attribute_values = ''`
        recs.set("import_attribute_values", "").await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_import_attribute_values(self)` (product_template.py:740).
    pub(crate) async fn _inverse_import_attribute_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `raise ValueError('This field can only be used to import products.')`
        Err(OdooError::internal("This field can only be used to import products."))
    }
}

method! {
    /// `_compute_base_unit_count(self)` (product_template.py:744),
    /// `@api.depends('product_variant_ids', 'product_variant_ids.base_unit_count')`.
    pub(crate) async fn _compute_base_unit_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.base_unit_count = 0`
        recs.set("base_unit_count", 0).await?;
        // Python: `for template in self.filtered(lambda template: len(template.product_variant_ids) == 1):`
        let single_variant = recs
            .filtered(|template| {
                Box::pin(async move {
                    let variants = template.recs("product_variant_ids").await?;
                    Ok(variants.len() == 1)
                })
            })
            .await?;
        for template in single_variant.iter() {
            // Python: `template.base_unit_count = template.product_variant_ids.base_unit_count`
            let variants = template.recs("product_variant_ids").await?;
            let count = variants.get("base_unit_count").await?;
            template.set("base_unit_count", count).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_base_unit_count(self)` (product_template.py:749).
    pub(crate) async fn _set_base_unit_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let variants = template.recs("product_variant_ids").await?;
            if variants.len() == 1 {
                // Python: `template.product_variant_ids.base_unit_count = template.base_unit_count`
                let count = template.get("base_unit_count").await?;
                variants.set("base_unit_count", count).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_base_unit_id(self)` (product_template.py:755),
    /// `@api.depends('product_variant_ids', 'product_variant_ids.base_unit_count')`.
    pub(crate) async fn _compute_base_unit_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.base_unit_id = self.env['product.base.unit']` — the empty recordset
        recs.set("base_unit_id", false).await?;
        // Python: `for template in self.filtered(lambda template: len(template.product_variant_ids) == 1):`
        let single_variant = recs
            .filtered(|template| {
                Box::pin(async move {
                    let variants = template.recs("product_variant_ids").await?;
                    Ok(variants.len() == 1)
                })
            })
            .await?;
        for template in single_variant.iter() {
            // Python: `template.base_unit_id = template.product_variant_ids.base_unit_id`
            let variants = template.recs("product_variant_ids").await?;
            let base_unit_id = variants.get("base_unit_id").await?;
            template.set("base_unit_id", base_unit_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_base_unit_id(self)` (product_template.py:760).
    pub(crate) async fn _set_base_unit_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let variants = template.recs("product_variant_ids").await?;
            if variants.len() == 1 {
                // Python: `template.product_variant_ids.base_unit_id = template.base_unit_id`
                let base_unit_id = template.get("base_unit_id").await?;
                variants.set("base_unit_id", base_unit_id).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_base_unit_price(self, price)` (product_template.py:765).
    pub(crate) async fn _get_base_unit_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let price: Value = p.get("price", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let base_unit_count = recs.get("base_unit_count").await?;
        // Python: `return self.base_unit_count and price / self.base_unit_count` — the
        // falsy count is returned as is (Python `and`).
        if !base_unit_count.is_truthy() {
            return Ok(Ret::Value(base_unit_count));
        }
        Ok(Ret::Value(Value::from(price.to_f64().unwrap_or(0.0) / base_unit_count.to_f64().unwrap_or(0.0))))
    }
}

method! {
    /// `_compute_base_unit_price(self)` (product_template.py:770),
    /// `@api.depends('list_price', 'base_unit_count')`.
    pub(crate) async fn _compute_base_unit_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.base_unit_price = template._get_base_unit_price(template.list_price)`
            let list_price = template.get("list_price").await?;
            let price = into_value(template.call("_get_base_unit_price", &[list_price], &Object::new()).await?);
            template.set("base_unit_price", price).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_base_unit_name(self)` (product_template.py:775),
    /// `@api.depends('uom_name', 'base_unit_id.name')`.
    pub(crate) async fn _compute_base_unit_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            // Python: `template.base_unit_name = template.base_unit_id.name or template.uom_name`
            let base_unit_name = template.recs("base_unit_id").await?.get("name").await?;
            let name = if base_unit_name.is_truthy() {
                base_unit_name
            } else {
                template.get("uom_name").await?
            };
            template.set("base_unit_name", name).await?;
        }
        Ok(Ret::None)
    }
}
