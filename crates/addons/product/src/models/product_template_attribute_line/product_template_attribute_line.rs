//! Port of `odoo/addons/product/models/product_template_attribute_line.py`
//! (unit product-mdl-product_template_attribute_line):
//! `ProductTemplateAttributeLine` (`product.template.attribute.line`) —
//! attributes available on product.template with their selected values in a
//! m2m. Used as a configuration model to generate the appropriate
//! product.template.attribute.value.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `class ProductTemplateAttributeLine(models.Model)`
/// (product_template_attribute_line.py:8).
pub struct ProductTemplateAttributeLine;

impl ModelDef for ProductTemplateAttributeLine {
    fn module(&self) -> &'static str {
        "product"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("product.template.attribute.line") // _name
            .rec_name("attribute_id") // _rec_name
            .rec_names_search(&["attribute_id", "value_ids"]) // _rec_names_search
            .description("Product Template Attribute Line") // _description
            .order("sequence, attribute_id, id") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::many2one("product_tmpl_id", "product.template")
                .string("Product Template")
                .ondelete("cascade")
                .required(true)
                .index(true),
            FieldDef::integer("sequence").string("Sequence").default(v!(10)),
            FieldDef::many2one("attribute_id", "product.attribute")
                .string("Attribute")
                .ondelete("restrict")
                .required(true)
                .index(true),
            // Python leaves column1/column2 implicit; the setup computes them
            // from the two table names
            FieldDef::many2many(
                "value_ids",
                "product.attribute.value",
                "product_attribute_value_product_template_attribute_line_rel",
                "",
                "",
            )
            .string("Values")
            .domain("[('attribute_id', '=', attribute_id)]")
            .ondelete("restrict"),
            FieldDef::integer("value_count").compute("_compute_value_count").store(true),
            FieldDef::one2many("product_template_value_ids", "product.template.attribute.value", "attribute_line_id")
                .string("Product Attribute Values"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('value_ids')
            Method::new("_compute_value_count", _compute_value_count).depends(&["value_ids"]),
            // @api.onchange('attribute_id')
            Method::new("_onchange_attribute_id", _onchange_attribute_id).onchange(&["attribute_id"]),
            // @api.constrains('active', 'value_ids', 'attribute_id')
            Method::new("_check_valid_values", _check_valid_values)
                .constrains(&["active", "value_ids", "attribute_id"]),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("_update_product_template_attribute_values", _update_product_template_attribute_values),
            Method::new("_without_no_variant_attributes", _without_no_variant_attributes),
            Method::new("_is_configurable", _is_configurable),
            // @api.readonly
            Method::new("action_open_attribute_values", action_open_attribute_values).readonly(),
        ]
    }
}

method! {
    /// `_compute_value_count(self)` (product_template_attribute_line.py:45),
    /// `@api.depends('value_ids')`.
    pub async fn _compute_value_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let count = record.recs("value_ids").await?.len();
            record.set("value_count", count as i64).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_attribute_id(self)` (product_template_attribute_line.py:49),
    /// `@api.onchange('attribute_id')`.
    pub async fn _onchange_attribute_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if self.attribute_id.create_variant == 'no_variant':`
        let attribute_id = recs.recs("attribute_id").await?;
        if attribute_id.get("create_variant").await?.as_str() == Some("no_variant") {
            // Python: `self.value_ids = self.env['product.attribute.value'].search(
            //     [('attribute_id', '=', self.attribute_id.id)])`
            let attribute = attribute_id.get("id").await?;
            let found = recs
                .model("product.attribute.value")
                .search(&v!([v!(["attribute_id", "=", attribute])]), 0, None, None)
                .await?;
            recs.set("value_ids", super::rec_ids_value(&found)?).await?;
        } else {
            // Python: `self.value_ids = self.value_ids.filtered(
            //     lambda pav: pav.attribute_id == self.attribute_id)`
            let value_ids = recs.recs("value_ids").await?;
            let filtered = value_ids
                .filtered(|pav| {
                    let attribute_id = attribute_id.clone();
                    Box::pin(async move { Ok(pav.recs("attribute_id").await? == attribute_id) })
                })
                .await?;
            recs.set("value_ids", super::rec_ids_value(&filtered)?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_valid_values(self)` (product_template_attribute_line.py:60),
    /// `@api.constrains('active', 'value_ids', 'attribute_id')`.
    pub async fn _check_valid_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for ptal in recs.iter() {
            // Python: `if ptal.active and not ptal.value_ids:`
            if ptal.get("active").await?.is_truthy() && ptal.recs("value_ids").await?.is_empty() {
                let attribute = ptal.recs("attribute_id").await?.get("display_name").await?.to_string();
                let product = ptal.recs("product_tmpl_id").await?.get("display_name").await?.to_string();
                return Err(OdooError::validation(format!(
                    "The attribute {attribute} must have at least one value for the product {product}."
                )));
            }
            let attribute_id = ptal.recs("attribute_id").await?;
            for pav in ptal.recs("value_ids").await?.iter() {
                // Python: `if pav.attribute_id != ptal.attribute_id:`
                if pav.recs("attribute_id").await? != attribute_id {
                    let product = ptal.recs("product_tmpl_id").await?.get("display_name").await?.to_string();
                    let value = pav.get("display_name").await?.to_string();
                    let attribute = attribute_id.get("display_name").await?.to_string();
                    return Err(OdooError::validation(format!(
                        "On the product {product} you cannot associate the value {value} \
                         with the attribute {attribute} because they do not match."
                    )));
                }
            }
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `create(vals_list)` (product_template_attribute_line.py:81),
    /// `@api.model_create_multi`. Override to:
    /// - Activate archived lines having the same configuration (if they exist)
    ///   instead of creating new lines.
    /// - Set up related values and related variants.
    ///
    /// Reactivating existing lines allows to re-use existing variants when
    /// possible, keeping their configuration and avoiding duplication.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // a single dict (the backward compatibility form) is a one-element list
        let items: Vec<Value> = match &vals_list_value {
            Value::Object(_) => vec![vals_list_value.clone()],
            other => other.as_slice().unwrap_or_default().to_vec(),
        };
        let mut vals_list: Vec<Object> = Vec::with_capacity(items.len());
        for item in &items {
            vals_list.push(Object::from_value(item)?);
        }
        let mut create_values: Vec<Object> = Vec::new();
        // Python: `activated_lines = self.env['product.template.attribute.line']`
        let mut activated_lines = recs.model("product.template.attribute.line");
        for value in &vals_list {
            // Python: `vals = dict(value, active=value.get('active', True))`
            let mut vals = value.clone();
            let active = value.get("active").cloned().unwrap_or(v!(true));
            vals.insert("active".to_string(), active);
            // While not ideal for peformance, this search has to be done at each
            // step to exclude the lines that might have been activated at a
            // previous step. Since `vals_list` will likely be a small list in
            // all use cases, this is an acceptable trade-off.
            // Python: `vals.pop('product_tmpl_id', 0)` / `vals.pop('attribute_id', 0)`
            let product_tmpl_id = vals.shift_remove("product_tmpl_id").unwrap_or(v!(0));
            let attribute_id = vals.shift_remove("attribute_id").unwrap_or(v!(0));
            let archived_ptal = recs
                .search(
                    &v!([
                        v!(["active", "=", false]),
                        v!(["product_tmpl_id", "=", product_tmpl_id]),
                        v!(["attribute_id", "=", attribute_id]),
                    ]),
                    0,
                    Some(1),
                    None,
                )
                .await?;
            if !archived_ptal.is_empty() {
                // Write given `vals` in addition of `active` to ensure
                // `value_ids` or other fields passed to `create` are saved too,
                // but change the context to avoid updating the values and the
                // variants until all the expected lines are created/updated.
                // Python: `archived_ptal.with_context(
                //     update_product_template_attribute_values=False).write(vals)`
                archived_ptal
                    .with_context(vals! {"update_product_template_attribute_values": false})
                    .call("write", &[Value::Object(vals)], &Object::new())
                    .await?;
                // Python: `activated_lines += archived_ptal`
                activated_lines = activated_lines.concat_one(&archived_ptal)?;
            } else {
                create_values.push(value.clone());
            }
        }
        // Python: `res = activated_lines + super().create(create_values)`
        let created = cx
            .call_super(
                recs,
                &[Value::from_vec(create_values.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                &Object::new(),
            )
            .await?;
        let created = super::ret_records(created, "product.template.attribute.line.create super")?;
        let res = activated_lines.concat_one(&created)?;
        // Python: `if self.env.context.get('update_product_template_attribute_values', True):`
        if recs
            .env()
            .context()
            .get("update_product_template_attribute_values")
            .map(Value::is_truthy)
            .unwrap_or(true)
        {
            res.call("_update_product_template_attribute_values", &[], &Object::new()).await?;
        }
        Ok(Ret::Records(res))
    }
}

method! {
    /// `write(vals)` (product_template_attribute_line.py:117). Override to:
    /// - Add constraints to prevent doing changes that are not supported such
    ///   as modifying the template or the attribute of existing lines.
    /// - Clean up related values and related variants when archiving or when
    ///   updating `value_ids`.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let mut values = vals;
        // Python: `if 'product_tmpl_id' in values:`
        if values.contains_key("product_tmpl_id") {
            for ptal in recs.iter() {
                let current = ptal.recs("product_tmpl_id").await?.get("id").await?;
                let target = values.get("product_tmpl_id").unwrap_or(&Value::Null);
                // Python: `if ptal.product_tmpl_id.id != values['product_tmpl_id']:`
                if !current.py_eq(target) {
                    let attribute = ptal.recs("attribute_id").await?.get("display_name").await?.to_string();
                    let product_src = ptal.recs("product_tmpl_id").await?.get("display_name").await?.to_string();
                    let product_dest = target.to_string();
                    return Err(OdooError::user(format!(
                        "You cannot move the attribute {attribute} from the product \
                         {product_src} to the product {product_dest}."
                    )));
                }
            }
        }
        // Python: `if 'attribute_id' in values:`
        if values.contains_key("attribute_id") {
            for ptal in recs.iter() {
                let current = ptal.recs("attribute_id").await?.get("id").await?;
                let target = values.get("attribute_id").unwrap_or(&Value::Null);
                // Python: `if ptal.attribute_id.id != values['attribute_id']:`
                if !current.py_eq(target) {
                    let product = ptal.recs("product_tmpl_id").await?.get("display_name").await?.to_string();
                    let attribute_src = ptal.recs("attribute_id").await?.get("display_name").await?.to_string();
                    let attribute_dest = target.to_string();
                    return Err(OdooError::user(format!(
                        "On the product {product} you cannot transform the attribute \
                         {attribute_src} into the attribute {attribute_dest}."
                    )));
                }
            }
        }
        // Remove all values while archiving to make sure the line is clean if it
        // is ever activated again.
        // Python: `if not values.get('active', True): values['value_ids'] = [Command.clear()]`
        if !values.get("active").map(Value::is_truthy).unwrap_or(true) {
            values.insert("value_ids".to_string(), v!([v!([5, 0, 0])]));
        }
        let had_active = values.contains_key("active");
        let res = cx.call_super(recs, &[Value::Object(values)], &Object::new()).await?;
        // Python: `if 'active' in values:`
        if had_active {
            recs.env().flush_all().await?;
            recs.model("product.template")
                .invalidate_model(Some(&["attribute_line_ids"]), true)
                .await?;
        }
        // If coming from `create`, no need to update the values and the variants
        // before all lines are created.
        // Python: `if self.env.context.get('update_product_template_attribute_values', True):`
        if recs
            .env()
            .context()
            .get("update_product_template_attribute_values")
            .map(Value::is_truthy)
            .unwrap_or(true)
        {
            recs.call("_update_product_template_attribute_values", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

method! {
    /// `unlink(self)` (product_template_attribute_line.py:160). Override to:
    /// - Archive the line if unlink is not possible.
    /// - Clean up related values and related variants.
    ///
    /// Archiving is typically needed when the line has values that can't be
    /// deleted because they are referenced elsewhere (on a variant that can't
    /// be deleted, on a sales order line, ...).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Try to remove the values first to remove some potentially blocking
        // references, which typically works:
        // - For single value lines because the values are directly removed from
        //   the variants.
        // - For values that are present on variants that can be deleted.
        // Python: `self.product_template_value_ids._only_active().unlink()`
        let only_active = super::ret_records(
            recs.recs("product_template_value_ids").await?.call("_only_active", &[], &Object::new()).await?,
            "product.template.attribute.value._only_active",
        )?;
        only_active.call("unlink", &[], &Object::new()).await?;
        // Keep a reference to the related templates before the deletion.
        // Python: `templates = self.product_tmpl_id`
        let templates = recs.recs("product_tmpl_id").await?;
        // Now delete or archive the lines.
        // Python: `ptal_to_archive = self.env['product.template.attribute.line']`
        let mut ptal_to_archive = recs.model("product.template.attribute.line");
        for ptal in recs.iter() {
            // Python: `with self.env.cr.savepoint(), tools.mute_logger('odoo.sql_db'):
            //     super(ProductTemplateAttributeLine, ptal).unlink()`
            let cr = recs.env().cr().clone();
            let result = cr
                .in_savepoint(|_| async {
                    cx.call_super(&ptal, &[], &Object::new()).await.map(|_| ())
                })
                .await;
            if result.is_err() {
                // We catch all kind of exceptions to be sure that the operation
                // doesn't fail.
                ptal_to_archive = ptal_to_archive.concat_one(&ptal)?;
            }
        }
        // Python: `ptal_to_archive.action_archive()  # only calls write if there are records`
        ptal_to_archive.call("action_archive", &[], &Object::new()).await?;
        // For archived lines `_update_product_template_attribute_values` is
        // implicitly called during the `write` above, but for products that used
        // unlinked lines `_create_variant_ids` has to be called manually.
        // Python: `(templates - ptal_to_archive.product_tmpl_id)._create_variant_ids()`
        let archived_templates = ptal_to_archive.recs("product_tmpl_id").await?;
        templates
            .difference(&archived_templates)?
            .call("_create_variant_ids", &[], &Object::new())
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_update_product_template_attribute_values(self)`
    /// (product_template_attribute_line.py:194): create or unlink
    /// `product.template.attribute.value` for each line in `self` based on
    /// `value_ids`.
    ///
    /// The goal is to delete all values that are not in `value_ids`, to
    /// activate those in `value_ids` that are currently archived, and to create
    /// those in `value_ids` that didn't exist.
    ///
    /// This is a trick for the form view and for performance in general,
    /// because we don't want to generate in advance all possible values for all
    /// templates, but only those that will be selected.
    pub async fn _update_product_template_attribute_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `ProductTemplateAttributeValue = self.env['product.template.attribute.value']`
        let product_template_attribute_value = recs.model("product.template.attribute.value");
        let mut ptav_to_create: Vec<Object> = Vec::new();
        // Python: `ptav_to_unlink = ProductTemplateAttributeValue`
        let mut ptav_to_unlink = product_template_attribute_value.clone();
        for ptal in recs.iter() {
            // Python: `ptav_to_activate = ProductTemplateAttributeValue`
            let mut ptav_to_activate = product_template_attribute_value.clone();
            // Python: `remaining_pav = set(ptal.value_ids.ids)`
            let mut remaining_pav: std::collections::HashSet<i64> =
                ptal.recs("value_ids").await?.int_ids()?.into_iter().collect();
            for ptav in ptal.recs("product_template_value_ids").await?.iter() {
                // Python: `ptav.product_attribute_value_id.id` — the id (or the
                // falsy empty m2o)
                let pav_id = ptav.recs("product_attribute_value_id").await?.get("id").await?;
                match pav_id.as_i64() {
                    // Python: `if ptav.product_attribute_value_id.id not in remaining_pav:`
                    Some(id) if !remaining_pav.contains(&id) => {
                        // Remove values that existed but don't exist anymore, but
                        // ignore those that are already archived because if they are
                        // archived it means they could not be deleted previously.
                        if ptav.get("ptav_active").await?.is_truthy() {
                            ptav_to_unlink = ptav_to_unlink.concat_one(&ptav)?;
                        }
                    }
                    // an empty m2o id (`False`) is never in the set, like Python
                    None => {
                        if ptav.get("ptav_active").await?.is_truthy() {
                            ptav_to_unlink = ptav_to_unlink.concat_one(&ptav)?;
                        }
                    }
                    // Python: `else:` — activate corresponding values that are
                    // currently archived.
                    Some(id) => {
                        remaining_pav.remove(&id);
                        if !ptav.get("ptav_active").await?.is_truthy() {
                            ptav_to_activate = ptav_to_activate.concat_one(&ptav)?;
                        }
                    }
                }
            }
            // Python: `ptav_groups = ProductTemplateAttributeValue._read_group(
            //     [('ptav_active', '=', False), ('product_tmpl_id', '=', ptal.product_tmpl_id.id),
            //      ('attribute_id', '=', ptal.attribute_id.id),
            //      ('product_attribute_value_id', 'in', list(remaining_pav))],
            //     groupby=["product_attribute_value_id"], aggregates=["id:recordset"])`
            let ptal_id = ptal.get("id").await?;
            let tmpl_id = ptal.recs("product_tmpl_id").await?.get("id").await?;
            let attribute_id = ptal.recs("attribute_id").await?.get("id").await?;
            let remaining_list = Value::from_vec(remaining_pav.iter().copied().map(Value::Int).collect::<Vec<Value>>());
            let ptav_groups = super::ret_value(
                product_template_attribute_value
                    .call(
                        "_read_group",
                        &[],
                        &vals! {
                            "domain": v!([
                                v!(["ptav_active", "=", false]),
                                v!(["product_tmpl_id", "=", tmpl_id]),
                                v!(["attribute_id", "=", attribute_id]),
                                v!(["product_attribute_value_id", "in", remaining_list]),
                            ]),
                            "groupby": v!(["product_attribute_value_id"]),
                            "aggregates": v!(["id:recordset"]),
                        },
                    )
                    .await?,
                "product.template.attribute.value._read_group",
            )?;
            // a row is a `(pav_id, ptav_ids)` tuple; the relational groupby
            // crosses as its id and the `:recordset` aggregate as the list of
            // the ptav ids (contract §13)
            for row in ptav_groups.as_slice().unwrap_or_default() {
                let parts = row.as_slice().unwrap_or_default();
                let pav_id = parts.first().and_then(Value::as_i64);
                let first_ptav_id = parts.get(1).and_then(Value::as_slice).and_then(|ids| ids.first().and_then(Value::as_i64));
                if let (Some(pav_id), Some(ptav_id)) = (pav_id, first_ptav_id) {
                    // Python: `ptav = ptav[0]; ptav.write({'ptav_active': True, 'attribute_line_id': ptal.id})`
                    let ptav = product_template_attribute_value.browse(vec![Id::Db(ptav_id)]);
                    ptav.call(
                        "write",
                        &[Value::Object(vals! {"ptav_active": true, "attribute_line_id": ptal_id.clone()})],
                        &Object::new(),
                    )
                    .await?;
                    // Python: `ptav_to_unlink -= ptav`
                    ptav_to_unlink = ptav_to_unlink.difference(&ptav)?;
                    // Python: `remaining_pav.remove(pav.id)`
                    remaining_pav.remove(&pav_id);
                }
            }
            // Python: `remaining_pav = self.env['product.attribute.value'].sudo().browse(
            //     sorted(remaining_pav))`
            let mut sorted_remaining: Vec<i64> = remaining_pav.iter().copied().collect();
            sorted_remaining.sort_unstable();
            let remaining_pav = recs.model("product.attribute.value").sudo(true).browse(sorted_remaining);
            for pav in remaining_pav.iter() {
                // Python: `ptav_to_create.append({'product_attribute_value_id': pav.id,
                //     'attribute_line_id': ptal.id, 'price_extra': pav.default_extra_price})`
                ptav_to_create.push(vals! {
                    "product_attribute_value_id": pav.get("id").await?,
                    "attribute_line_id": ptal_id.clone(),
                    "price_extra": pav.get("default_extra_price").await?,
                });
            }
            // Handle active at each step in case a following line might want to
            // re-use a value that was archived at a previous step.
            // Python: `ptav_to_activate.write({'ptav_active': True})`
            if !ptav_to_activate.is_empty() {
                ptav_to_activate
                    .call("write", &[Value::Object(vals! {"ptav_active": true})], &Object::new())
                    .await?;
            }
            // Python: `ptav_to_unlink.write({'ptav_active': False})`
            if !ptav_to_unlink.is_empty() {
                ptav_to_unlink
                    .call("write", &[Value::Object(vals! {"ptav_active": false})], &Object::new())
                    .await?;
            }
        }
        if !ptav_to_unlink.is_empty() {
            ptav_to_unlink.call("unlink", &[], &Object::new()).await?;
        }
        // Python: `ProductTemplateAttributeValue.create(ptav_to_create)`
        if !ptav_to_create.is_empty() {
            product_template_attribute_value
                .call(
                    "create",
                    &[Value::from_vec(ptav_to_create.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                    &Object::new(),
                )
                .await?;
        }
        // Python: `if self.env.context.get('create_product_product', True):`
        if recs.env().context().get("create_product_product").map(Value::is_truthy).unwrap_or(true) {
            // Python: `self.product_tmpl_id._create_variant_ids()`
            recs.recs("product_tmpl_id").await?.call("_create_variant_ids", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_without_no_variant_attributes(self)`
    /// (product_template_attribute_line.py:257).
    pub async fn _without_no_variant_attributes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let filtered = recs
            .filtered(|ptal| {
                Box::pin(async move {
                    Ok(ptal.recs("attribute_id").await?.get("create_variant").await?.as_str() != Some("no_variant"))
                })
            })
            .await?;
        Ok(filtered.into())
    }
}

method! {
    /// `_is_configurable(self)` (product_template_attribute_line.py:260).
    pub async fn _is_configurable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let value_ids = recs.recs("value_ids").await?;
        // Python: `len(self.value_ids) >= 2 or self.attribute_id.display_type == 'multi'
        //     or self.value_ids.is_custom` — short-circuits, so `is_custom` is
        // only reached for a recordset of length 0 or 1 (its `get` is safe)
        if value_ids.len() >= 2 {
            return Ok(Ret::Value(v!(true)));
        }
        if recs.recs("attribute_id").await?.get("display_type").await?.as_str() == Some("multi") {
            return Ok(Ret::Value(v!(true)));
        }
        Ok(Ret::Value(Value::from(value_ids.get("is_custom").await?.is_truthy())))
    }
}

method! {
    /// `action_open_attribute_values(self)`
    /// (product_template_attribute_line.py:269), `@api.readonly`.
    pub async fn action_open_attribute_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let attribute_name = recs.recs("attribute_id").await?.get("name").await?.to_string();
        let ptav_ids = recs.recs("product_template_value_ids").await?.int_ids()?;
        // Python: `self.env.ref('product.product_template_attribute_value_view_tree').id`
        let view = recs
            .env()
            .ref_("product.product_template_attribute_value_view_tree", true)
            .await?
            .unwrap_or_else(|| recs.env().model("ir.ui.view"));
        let view_id = view.get("id").await?;
        Ok(Ret::Value(vals! {
            "type": "ir.actions.act_window",
            "name": attribute_name,
            "res_model": "product.template.attribute.value",
            "view_mode": "list,form",
            "domain": v!([v!(["id", "in", Value::from_vec(ptav_ids.into_iter().map(Value::Int).collect::<Vec<Value>>())])]),
            "views": v!([v!([view_id, "list"])]),
            "context": vals! {
                "search_default_active": 1,
                "product_invisible": true,
            },
        }
        .into()))
    }
}
