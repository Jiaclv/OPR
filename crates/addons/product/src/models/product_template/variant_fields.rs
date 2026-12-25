//! Port of `odoo/addons/product/models/product_template.py` lines 427-567
//! (unit product-mdl-product_template): the plumbing that mirrors a field
//! between a template and its variants (`barcode`, `default_code`,
//! `standard_price`, `volume`, `weight`), the quantity computes of
//! `ProductTemplate` and their search methods.

use odoo::prelude::*;
use odoo_orm::domains::{Domain, NEGATIVE_CONDITION_OPERATORS};
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::shared::{db_id, into_value, res_id_key};

method! {
    /// `_compute_template_field_from_variant_field(self, fname, default=False,
    /// multi_variant=False)` (product_template.py:427): set the value of the
    /// given field based on the template variant values.
    ///
    /// Equals to product_variant_ids[fname] if it's a single variant product.
    /// Otherwise, sets the value specified in ``default``.
    /// It's used to compute fields like barcode, weight, volume..
    ///
    /// - param fname: name of the field to compute
    ///   (field name must be identical between product.product & product.template models)
    /// - param default: default value to set when there are multiple or no variants on the template
    /// - param multi_variant: if True, set the value only when all variants share the same
    ///   value, otherwise leave the template field unchanged.
    /// - returns: None
    pub(crate) async fn _compute_template_field_from_variant_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        let default: Value = p.get("default", Value::Bool(false))?;
        let multi_variant: bool = p.get("multi_variant", false)?;
        p.done()?;
        for template in recs.iter() {
            let variants = template.recs("product_variant_ids").await?;
            let variant_count = variants.len();
            if variant_count == 1 {
                // Python: `template[fname] = template.product_variant_ids[fname]`
                let value = variants.get(&fname).await?;
                template.set(&fname, value).await?;
            } else if variant_count == 0 && recs.env().context().get("active_test").map_or(true, Value::is_truthy) {
                // If the product has no active variants, retry without the active_test
                let template_ctx = template.with_context(vals! {"active_test": false});
                template_ctx
                    .call(
                        "_compute_template_field_from_variant_field",
                        &[Value::from(fname.as_str())],
                        &vals! {"default": default.clone(), "multi_variant": multi_variant},
                    )
                    .await?;
            } else if multi_variant {
                // Python: `values = template.product_variant_ids.mapped(fname); if len(set(values)) == 1:`
                let values = variants.mapped(&fname).await?;
                let mut unique: Vec<&Value> = Vec::new();
                for value in &values {
                    if !unique.iter().any(|seen| seen.py_eq(value)) {
                        unique.push(value);
                    }
                }
                if unique.len() == 1 {
                    template.set(&fname, unique[0].clone()).await?;
                }
            } else {
                template.set(&fname, default.clone()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_product_variant_field(self, fname, update_all_variants=False)`
    /// (product_template.py:458): propagate the value of the given field from
    /// the templates to their unique variant(s).
    ///
    /// - param fname: name of the field whose value should be propagated to the variant.
    ///   (field name must be identical between product.product & product.template models)
    /// - param update_all_variants: if True, propagate to all variants, not just single-variant products.
    pub(crate) async fn _set_product_variant_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        let update_all_variants: bool = p.get("update_all_variants", false)?;
        p.done()?;
        for template in recs.iter() {
            let variants = template.recs("product_variant_ids").await?;
            let count = variants.len();
            if count == 1 || (update_all_variants && count > 1) {
                // Python: `template.product_variant_ids[fname] = template[fname]`
                let value = template.get(&fname).await?;
                variants.set(&fname, value).await?;
            } else if count == 0 {
                // Python: `archived_variants = template.with_context(active_test=False).product_variant_ids`
                let archived_variants = template
                    .with_context(vals! {"active_test": false})
                    .recs("product_variant_ids")
                    .await?;
                let archived_count = archived_variants.len();
                if archived_count == 1 || (update_all_variants && archived_count > 1) {
                    let value = template.get(&fname).await?;
                    archived_variants.set(&fname, value).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_standard_price(self)` (product_template.py:477),
    /// `@api.depends_context('company')`, `@api.depends('product_variant_ids.standard_price')`.
    pub(crate) async fn _compute_standard_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Depends on force_company context because standard_price is company_dependent
        // on the product_product
        recs.call("_compute_template_field_from_variant_field", &[v!("standard_price")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_set_standard_price(self)` (product_template.py:482).
    pub(crate) async fn _set_standard_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_set_product_variant_field", &[v!("standard_price")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_search_standard_price(self, operator, value)` (product_template.py:485).
    pub(crate) async fn _search_standard_price(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            // Python: `return NotImplemented` — the ORM retries with the
            // positive operator; the port's search machinery reports a search
            // method's `Ret::None` as an error (see the status file).
            return Ok(Ret::None);
        }
        Ok(Ret::Value(Value::from_vec(vec![Value::from_vec(vec![
            Value::from("product_variant_ids.standard_price"),
            Value::from(operator.as_str()),
            value,
        ])])))
    }
}

method! {
    /// `_compute_is_storable(self)` (product_template.py:491),
    /// `@api.depends('type')`.
    pub(crate) async fn _compute_is_storable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.filtered(lambda t: t.type != 'consu' and t.is_storable).is_storable = False`
        let to_reset = recs
            .filtered(|t| {
                Box::pin(async move {
                    Ok(!t.get("type").await?.py_eq(&Value::from("consu"))
                        && t.get("is_storable").await?.is_truthy())
                })
            })
            .await?;
        to_reset.set("is_storable", false).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_qty_update_button(self)` (product_template.py:495),
    /// `@api.depends('product_variant_count', 'is_storable')`.
    pub(crate) async fn _compute_show_qty_update_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            // Python: `product.show_qty_update_button = product.product_variant_count > 1`
            let count = product.get("product_variant_count").await?;
            product.set("show_qty_update_button", count.to_i64().unwrap_or(0) > 1).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_quantities(self)` (product_template.py:499).
    pub(crate) async fn _compute_quantities(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `res = self._compute_quantities_dict()` — the dict crosses
        // keyed by the decimal string of the id (contract §13).
        let res = into_value(recs.call("_compute_quantities_dict", &[], &Object::new()).await?);
        let fields = ["qty_available", "virtual_available", "incoming_qty", "outgoing_qty", "free_qty"];
        for template in recs.iter() {
            let id_key = res_id_key(&template.id()?)?;
            let entry = res.get(&id_key).cloned().unwrap_or(Value::Bool(false));
            for field in fields {
                // Python: `template[field] = res[template.id][field]`
                let value = entry.get(field).cloned().unwrap_or(Value::Int(0));
                template.set(field, value).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_quantities_dict(self)` (product_template.py:506).
    pub(crate) async fn _compute_quantities_dict(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let quantities_fields = ["qty_available", "virtual_available", "incoming_qty", "outgoing_qty", "free_qty"];
        // Python: `variants_available = {p['id']: p for p in
        //          self.product_variant_ids._origin.read(quantities_fields)}`
        let origins = recs.recs("product_variant_ids").await?.origin();
        let rows = origins.read(Some(&quantities_fields), "_classic_read").await?;
        let mut variants_available = Object::new();
        for row in rows {
            let id = row.get("id").and_then(Value::as_i64).unwrap_or(0);
            variants_available.insert(id.to_string(), Value::Object(row));
        }
        // Python: `prod_available = {}`
        let mut prod_available = Object::new();
        for template in recs.iter() {
            // Python: `prod_available[template.id] = {field: 0 for field in quantities_fields}`
            let mut totals = Object::new();
            for field in quantities_fields {
                totals.insert(field.to_string(), Value::Int(0));
            }
            let variants = template.recs("product_variant_ids").await?.origin();
            for variant in variants.iter() {
                let variant_id = db_id(&variant.id()?)?.to_string();
                for field in quantities_fields {
                    // Python: `prod_available[template.id][field] += variants_available[p.id][field]`
                    let variant_value = variants_available
                        .get(&variant_id)
                        .and_then(|row| row.get(field))
                        .and_then(Value::to_f64)
                        .unwrap_or(0.0);
                    let total = totals.get(field).and_then(Value::to_f64).unwrap_or(0.0);
                    totals.insert(field.to_string(), Value::from(total + variant_value));
                }
            }
            let key = res_id_key(&template.id()?)?;
            prod_available.insert(key, Value::Object(totals));
        }
        Ok(Ret::Value(Value::Object(prod_available)))
    }
}

method! {
    /// `_search_qty_available(self, operator, value)` (product_template.py:519).
    pub(crate) async fn _search_qty_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            // Python: `return NotImplemented` (see `_search_standard_price`)
            return Ok(Ret::None);
        }
        Ok(Ret::Value(Value::from_vec(vec![Value::from_vec(vec![
            Value::from("product_variant_ids.qty_available"),
            Value::from(operator.as_str()),
            value,
        ])])))
    }
}

method! {
    /// `_set_qty_available(self)` (product_template.py:524).
    pub(crate) async fn _set_qty_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let variants = template.recs("product_variant_ids").await?;
            if variants.len() != 1 {
                continue;
            }
            // Python: `template.product_variant_ids.qty_available = template.qty_available`
            let qty = template.get("qty_available").await?;
            variants.set("qty_available", qty).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_incoming_qty(self, operator, value)` (product_template.py:530)
    /// — `_search_product_quantity` is defined on `product.product`
    /// (product_product.py:559); the dynamic call resolves it there.
    pub(crate) async fn _search_incoming_qty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: Value = p.get("operator", Value::Null)?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        recs.call("_search_product_quantity", &[operator, value, v!("incoming_qty")], &Object::new()).await
    }
}

method! {
    /// `_search_outgoing_qty(self, operator, value)` (product_template.py:533).
    pub(crate) async fn _search_outgoing_qty(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: Value = p.get("operator", Value::Null)?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        recs.call("_search_product_quantity", &[operator, value, v!("outgoing_qty")], &Object::new()).await
    }
}

method! {
    /// `_search_virtual_available(self, operator, value)` (product_template.py:536).
    pub(crate) async fn _search_virtual_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        // Python: `domain = [('virtual_available', operator, value)]`
        let domain = Value::from_vec(vec![Value::from_vec(vec![
            Value::from("virtual_available"),
            Value::from(operator.as_str()),
            value,
        ])]);
        // Python: `product_variant_query = self.env['product.product']._search(domain)`
        let query = recs
            .model("product.product")
            ._search(&Domain::new(&domain)?, 0, None, None, true, false)
            .await?;
        // Python: `return [('product_variant_ids', 'in', product_variant_query)]`
        // — the Query travels as its token (contract §11).
        Ok(Ret::Value(Value::from_vec(vec![Value::from_vec(vec![
            Value::from("product_variant_ids"),
            Value::from("in"),
            query.to_token(),
        ])])))
    }
}

method! {
    /// `_compute_volume(self)` (product_template.py:542),
    /// `@api.depends('product_variant_ids.volume')`.
    pub(crate) async fn _compute_volume(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_compute_template_field_from_variant_field", &[v!("volume")], &vals! {"multi_variant": true}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_set_volume(self)` (product_template.py:545).
    pub(crate) async fn _set_volume(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_set_product_variant_field", &[v!("volume")], &vals! {"update_all_variants": true}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_weight(self)` (product_template.py:549),
    /// `@api.depends('product_variant_ids.weight')`.
    pub(crate) async fn _compute_weight(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_compute_template_field_from_variant_field", &[v!("weight")], &vals! {"multi_variant": true}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_set_weight(self)` (product_template.py:552).
    pub(crate) async fn _set_weight(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_set_product_variant_field", &[v!("weight")], &vals! {"update_all_variants": true}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_product_variant(self)` (product_template.py:555).
    pub(crate) async fn _compute_is_product_variant(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("is_product_variant", false).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_barcode(self)` (product_template.py:559),
    /// `@api.depends('product_variant_ids.barcode', 'product_variant_ids.active')`.
    pub(crate) async fn _compute_barcode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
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
            // Python: `template.barcode = template.product_variant_ids.barcode`
            let variants = template.recs("product_variant_ids").await?;
            let barcode = variants.get("barcode").await?;
            template.set("barcode", barcode).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_barcode(self)` (product_template.py:563).
    pub(crate) async fn _set_barcode(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.iter() {
            let variants = template.recs("product_variant_ids").await?;
            if variants.len() == 1 {
                // Python: `template.product_variant_ids.barcode = template.barcode`
                let barcode = template.get("barcode").await?;
                variants.set("barcode", barcode).await?;
            }
        }
        Ok(Ret::None)
    }
}
