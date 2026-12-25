//! Port of the CRUD and archive machinery of
//! `odoo/addons/product/models/product_product.py` (unit
//! product-mdl-product_product): `create`, `write`, `action_archive`,
//! `action_unarchive`, `unlink`, `_filter_to_unlink`, `_unlink_or_archive`,
//! `copy`, the onchanges and the small hook methods (product_product.py:592-628,
//! :895-1027, :450-451, :612-613, :1224-1267).

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use crate::product_product::{db_ids_of_value, rec_ids_value, ret_records, ret_records_or_ids, ret_value};

method! {
    /// `_get_invoice_policy(self)` (product_product.py:450).
    pub async fn _get_invoice_policy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_trigger_uom_warning(self)` (product_product.py:612).
    pub async fn _trigger_uom_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_onchange_standard_price(self)` (product_product.py:593),
    /// `@api.onchange('standard_price')`.
    pub async fn _onchange_standard_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.standard_price < 0:`
        if recs.get("standard_price").await?.to_f64().unwrap_or(0.0) < 0.0 {
            // Python: `raise ValidationError(_("The cost of a product can't be negative."))`
            return Err(OdooError::validation("The cost of a product can't be negative."));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_default_code(self)` (product_product.py:598),
    /// `@api.onchange('default_code')`.
    pub async fn _onchange_default_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self.default_code: return`
        if !recs.get("default_code").await?.is_truthy() {
            return Ok(Ret::None);
        }
        let default_code = recs.get("default_code").await?;
        let mut domain = vec![v!(["default_code", "=", default_code.clone()])];
        // Python: `if self.id.origin: domain.append(('id', '!=', self.id.origin))`
        let origin_id: Option<i64> = match recs.ids().first() {
            Some(Id::New(new_id)) => new_id.origin(),
            Some(_) => {
                return Err(OdooError::internal(
                    "'int' object has no attribute 'origin' (self.id.origin of a saved record)",
                ))
            }
            None => {
                return Err(OdooError::internal(
                    "'bool' object has no attribute 'origin' (self.id.origin of an empty recordset)",
                ))
            }
        };
        if let Some(origin) = origin_id {
            domain.push(v!(["id", "!=", origin]));
        }
        // Python: `if self.env['product.product'].search_count(domain, limit=1):`
        let count = recs.model("product.product").search_count(&Value::from_vec(domain), Some(1)).await?;
        if count > 0 {
            // Python: `return {'warning': {'title': _("Note:"),
            //     'message': _("The Reference '%s' already exists.", self.default_code)}}`
            return Ok(Ret::Value(vals! {
                "warning": vals! {
                    "title": "Note:",
                    "message": format!("The Reference '{}' already exists.", default_code.to_string()),
                },
            }
            .into()));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_uom_id(self)` (product_product.py:616),
    /// `@api.onchange('uom_id')`.
    pub async fn _onchange_uom_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self._origin.uom_id == self.uom_id or not self._trigger_uom_warning(): return`
        let origin_uom = recs.origin().recs("uom_id").await?;
        let uom = recs.recs("uom_id").await?;
        let triggered = ret_value(
            recs.call("_trigger_uom_warning", &[], &Object::new()).await?,
            "product.product._trigger_uom_warning",
        )?
        .is_truthy();
        if origin_uom == uom || !triggered {
            return Ok(Ret::None);
        }
        // Python: the warning message with the display names of both uoms
        let old_uom_name = origin_uom.get("display_name").await?.to_string();
        let new_uom_name = uom.get("display_name").await?.to_string();
        let message = format!(
            "Changing the unit of measure for your product will apply a conversion 1 {old_uom_name} = 1 {new_uom_name}.\n\
             All existing records (Sales orders, Purchase orders, etc.) using this product will be updated by \
             replacing the unit name."
        );
        // Python: `return {'warning': {'title': _('What to expect ?'), 'message': message}}`
        Ok(Ret::Value(vals! {
            "warning": vals! {
                "title": "What to expect ?",
                "message": message,
            },
        }
        .into()))
    }
}

method! {
    /// `create(self, vals_list)` (product_product.py:896),
    /// `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // Python: `products = super(ProductProduct,
        //     self.with_context(create_product_product=False)).create(vals_list)`
        let derived = recs.with_context(vals! {"create_product_product": false});
        let products = ret_records(cx.call_super(&derived, args, kwargs).await?, "product.product.create super")?;
        // Make sure the `create_product_product` context is not kept, unless it was already set.
        // Python: `products = products.with_env(self.env)`
        let products = products.with_env(recs.env().clone());
        // Python: `if any('barcode' in vals or 'company_id' in vals for vals in vals_list):`
        let needs_check = vals_list
            .as_slice()
            .unwrap_or_default()
            .iter()
            .any(|vals| vals.as_object().map(|o| o.contains_key("barcode") || o.contains_key("company_id")).unwrap_or(false));
        if needs_check {
            products.call("_check_barcode_uniqueness", &[], &Object::new()).await?;
        }
        Ok(products.into())
    }
}

method! {
    /// `write(self, vals)` (product_product.py:906).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        // Python: `if 'barcode' in vals or 'company_id' in vals:`
        if vals.contains_key("barcode") || vals.contains_key("company_id") {
            recs.call("_check_barcode_uniqueness", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

method! {
    /// `action_archive(self)` (product_product.py:912).
    pub async fn action_archive(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `records = self.filtered('active')`
        let records = recs.filtered_field("active").await?;
        // Python: `combo_items = self.env['product.combo.item'].search([('product_id', 'in', records.ids)])`
        let combo_items = recs
            .model("product.combo.item")
            .search(&v!([v!(["product_id", "in", rec_ids_value(&records)?])]), 0, None, None)
            .await?;
        if !combo_items.is_empty() {
            // Python: `combo_names = ', '.join(combo_items.combo_id.mapped('name'))`
            let names = combo_items.recs("combo_id").await?.mapped("name").await?;
            let combo_names = names.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
            // Python: `raise UserError(_("You cannot archive a product that is part of a combo. "
            //     "Please remove it from the following combos first: %s", combo_names))`
            return Err(OdooError::user(format!(
                "You cannot archive a product that is part of a combo. Please remove it from the following \
                 combos first: {combo_names}"
            )));
        }
        cx.call_super(recs, args, kwargs).await?;
        // We deactivate product templates which are active with no active variants.
        // Python: `records.product_tmpl_id.filtered(
        //     lambda product_tmpl: product_tmpl.active and not product_tmpl.product_variant_ids
        // ).action_archive()`
        let templates = records.recs("product_tmpl_id").await?;
        let to_archive = templates
            .filtered(|product_tmpl| {
                Box::pin(async move {
                    Ok(product_tmpl.get("active").await?.is_truthy() && product_tmpl.recs("product_variant_ids").await?.is_empty())
                })
            })
            .await?;
        to_archive.call("action_archive", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_unarchive(self)` (product_product.py:928).
    pub async fn action_unarchive(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `records = self.filtered(lambda rec: not rec.active)`
        let records = recs
            .filtered(|rec| Box::pin(async move { Ok(!rec.get("active").await?.is_truthy()) }))
            .await?;
        cx.call_super(recs, args, kwargs).await?;
        // We activate product templates which are inactive with active variants.
        // Python: `records.product_tmpl_id.filtered(
        //     lambda product_tmpl: not product_tmpl.active and product_tmpl.product_variant_ids
        // ).action_unarchive()`
        let templates = records.recs("product_tmpl_id").await?;
        let to_unarchive = templates
            .filtered(|product_tmpl| {
                Box::pin(async move {
                    Ok(!product_tmpl.get("active").await?.is_truthy() && !product_tmpl.recs("product_variant_ids").await?.is_empty())
                })
            })
            .await?;
        to_unarchive.call("action_unarchive", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `unlink(self)` (product_product.py:936).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.env.context.get('create_product_product') is False:
        //     return super().unlink()` — the *value* False, not any falsy one
        if matches!(recs.env().context().get("create_product_product"), Some(Value::Bool(false))) {
            return cx.call_super(recs, args, kwargs).await;
        }
        // Python: `unlink_products_ids = set(); unlink_templates_ids = set()`
        let mut unlink_products_ids: Vec<i64> = Vec::new();
        let mut unlink_templates_ids: Vec<i64> = Vec::new();
        // Check if products still exists, in case they've been unlinked by unlinking their template
        // Python: `existing_products = self.exists()`
        let existing_products = recs.exists().await?;
        // Python: `product_ids_by_template_id = {template.id: set(ids) for template, ids in
        //     self.with_context(active_test=False)._read_group(
        //         domain=[('product_tmpl_id', 'in', existing_products.product_tmpl_id.ids)],
        //         groupby=['product_tmpl_id'], aggregates=['id:array_agg'])}`
        let template_ids = rec_ids_value(&existing_products.recs("product_tmpl_id").await?)?;
        let rows = ret_value(
            recs.with_context(vals! {"active_test": false})
                .call(
                    "_read_group",
                    &[v!([v!(["product_tmpl_id", "in", template_ids])]), v!(["product_tmpl_id"]), v!(["id:array_agg"])],
                    &Object::new(),
                )
                .await?,
            "product.product._read_group",
        )?;
        let mut product_ids_by_template_id: std::collections::HashMap<i64, Vec<i64>> = std::collections::HashMap::new();
        for row in rows.as_slice().unwrap_or_default() {
            let parts = row.as_slice().unwrap_or_default();
            if let (Some(template_id), Some(ids)) = (parts.first().and_then(Value::as_i64), parts.get(1)) {
                product_ids_by_template_id.insert(template_id, db_ids_of_value(ids));
            }
        }
        for product in existing_products.iter() {
            // If there is an image set on the variant and no image set on the
            // template, move the image to the template.
            // Python: `if product.image_variant_1920 and not product.product_tmpl_id.image_1920:`
            let variant_image = product.get("image_variant_1920").await?;
            if variant_image.is_truthy() && !product.recs("product_tmpl_id").await?.get("image_1920").await?.is_truthy() {
                product.recs("product_tmpl_id").await?.set("image_1920", variant_image).await?;
            }
            // Check if the product is last product of this template...
            // Python: `has_other_products = product_ids_by_template_id.get(
            //     product.product_tmpl_id.id, set()) - {product.id}`
            let template_id = product.recs("product_tmpl_id").await?.get("id").await?;
            let product_id = product.get("id").await?.as_i64().unwrap_or_default();
            let has_other_products = template_id
                .as_i64()
                .and_then(|id| product_ids_by_template_id.get(&id))
                .map(|ids| ids.iter().any(|id| *id != product_id))
                .unwrap_or(false);
            // ... and do not delete product template if it's configured to be created "on demand"
            // Python: `if not has_other_products and not product.product_tmpl_id.has_dynamic_attributes():`
            let dynamic = ret_value(
                product
                    .recs("product_tmpl_id")
                    .await?
                    .call("has_dynamic_attributes", &[], &Object::new())
                    .await?,
                "product.template.has_dynamic_attributes",
            )?;
            if !has_other_products && !dynamic.is_truthy() {
                if let Some(id) = template_id.as_i64() {
                    unlink_templates_ids.push(id);
                }
            }
            if let Some(id) = product.get("id").await?.as_i64() {
                unlink_products_ids.push(id);
            }
        }
        // Python: `unlink_products = self.env['product.product'].browse(unlink_products_ids)`
        let unlink_products =
            recs.env().model("product.product").browse(unlink_products_ids.into_iter().map(Id::Db).collect::<Vec<_>>());
        // Python: `res = super(ProductProduct, unlink_products).unlink()`
        let res = cx.call_super(&unlink_products, args, kwargs).await?;
        // delete templates after calling super, as deleting template could lead to deleting
        // products due to ondelete='cascade'
        // Python: `unlink_templates = self.env['product.template'].browse(unlink_templates_ids)
        //     .unlink()`
        let unlink_templates =
            recs.env().model("product.template").browse(unlink_templates_ids.into_iter().map(Id::Db).collect::<Vec<_>>());
        unlink_templates.call("unlink", &[], &Object::new()).await?;
        Ok(res)
    }
}

method! {
    /// `_filter_to_unlink(self)` (product_product.py:969).
    pub async fn _filter_to_unlink(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(recs.clone().into())
    }
}

method! {
    /// `_unlink_or_archive(self, check_access=True)` (product_product.py:972):
    /// unlink or archive products. Try in batch as much as possible because it
    /// is much faster. Use dichotomy when an exception occurs.
    pub async fn _unlink_or_archive(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let check_access: bool = p.get("check_access", true)?;
        p.done()?;
        let mut self_recs = recs.clone();
        // Avoid access errors in case the products is shared amongst companies
        // but the underlying objects are not. If unlink fails because of an
        // AccessError (e.g. while recomputing fields), the 'write' call will
        // fail as well for the same reason since the field has been set to
        // recompute.
        // Python: `if check_access:`
        if check_access {
            self_recs.check_access("unlink").await?;
            self_recs.check_access("write").await?;
            self_recs = self_recs.sudo(true);
            // Python: `to_unlink = self._filter_to_unlink()`
            let to_unlink = ret_records(
                self_recs.call("_filter_to_unlink", &[], &Object::new()).await?,
                "product.product._filter_to_unlink",
            )?;
            // Python: `to_archive = self - to_unlink; to_archive.write({'active': False})`
            let to_archive = self_recs.difference(&to_unlink)?;
            to_archive.call("write", &[Value::Object(vals! {"active": false})], &Object::new()).await?;
            self_recs = to_unlink;
        }
        // Python: `with self.env.cr.savepoint(), tools.mute_logger('odoo.sql_db'): self.unlink()`
        let cr = self_recs.env().cr().clone();
        let result = cr
            .in_savepoint(|_| async { cx.call_super(&self_recs, &[], &Object::new()).await.map(|_| ()) })
            .await;
        if result.is_err() {
            // We catch all kind of exceptions to be sure that the operation
            // doesn't fail.
            // Python: `if len(self) > 1: ... dichotomy ... else:`
            if self_recs.len() > 1 {
                let half = self_recs.len() / 2;
                self_recs
                    .slice(0, Some(half))
                    .call("_unlink_or_archive", &[], &vals! {"check_access": false})
                    .await?;
                self_recs
                    .slice(half, None)
                    .call("_unlink_or_archive", &[], &vals! {"check_access": false})
                    .await?;
            } else if self_recs.get("active").await?.is_truthy() {
                // Note: this can still fail if something is preventing
                // from archiving.
                // This is the case from existing stock reordering rules.
                // Python: `self.write({'active': False})`
                self_recs.call("write", &[Value::Object(vals! {"active": false})], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `copy(self, default=None)` (product_product.py:1008): variants are
    /// generated depending on the configuration of attributes and values on
    /// the template, so copying them does not make sense.
    ///
    /// For convenience the template is copied instead and its first variant is
    /// returned.
    pub async fn copy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Value> = p.opt("default")?;
        p.done()?;
        // copy variant is disabled in https://github.com/odoo/odoo/pull/38303
        // this returns the first possible combination of variant to make it
        // works for now, need to be fixed to return product_variant_id if it's
        // possible in the future
        // Use tmp recordset in case we copy several variants from the same template
        // Python: `templates = [product.product_tmpl_id for product in self]`
        let mut templates: Vec<Records> = Vec::with_capacity(recs.len());
        for product in recs.iter() {
            templates.push(product.recs("product_tmpl_id").await?);
        }
        // Python: `templates_to_copy = self.env['product.template'].concat(templates)`
        let templates_to_copy = match templates.split_first() {
            Some((first, rest)) => first.clone().concat(rest.iter().cloned())?,
            None => recs.model("product.template"),
        };
        // Python: `new_templates = templates_to_copy.copy(default=default)`
        let new_templates = ret_records(
            templates_to_copy.call("copy", &[default.clone().unwrap_or(Value::Null)], &Object::new()).await?,
            "product.template.copy",
        )?;
        // Python: `new_products = self.env['product.product']; for new_template in new_templates:
        //     new_products += new_template.product_variant_id or new_template._create_first_product_variant()`
        let mut new_products = recs.model("product.product");
        for new_template in new_templates.iter() {
            // Python: `new_template.product_variant_id or new_template._create_first_product_variant()`
            let variant = new_template.recs("product_variant_id").await?;
            let variant = if !variant.is_empty() {
                variant
            } else {
                ret_records_or_ids(
                    new_template.call("_create_first_product_variant", &[], &Object::new()).await?,
                    recs,
                    "product.template._create_first_product_variant",
                )?
            };
            new_products = new_products.concat_one(&variant)?;
        }
        Ok(new_products.into())
    }
}
