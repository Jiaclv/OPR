//! Port of `odoo/addons/product/models/product_template.py` lines 1104-1267
//! (unit product-mdl-product_template): the variant creation machinery of
//! `ProductTemplate` — `_create_variant_ids`, `_prepare_variant_values`,
//! `has_dynamic_attributes` and the valid attribute lines compute.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::shared::{db_id, rec_ids_value, ret_bool, ret_records, ret_value};

/// The `frozenset(variant.product_template_attribute_value_ids.ids)` keys of
/// `_create_variant_ids`: the sorted ids of a ptav combination (a Python
/// recordset key is order-insensitive).
pub(crate) async fn ptav_key(ptavs: &Records) -> OdooResult<Vec<i64>> {
    let mut ids = ptavs.int_ids()?;
    ids.sort();
    Ok(ids)
}

/// `itertools.product(*value_lists)` (product_template.py:1164): the cartesian
/// product of the active value recordsets, as an index-walking iterator — the
/// Python iterator avoids a `MemoryError` in case of a huge number of
/// combinations.
struct CartesianProduct<'a> {
    lists: &'a [Records],
    indices: Vec<usize>,
    done: bool,
}

impl<'a> CartesianProduct<'a> {
    fn new(lists: &'a [Records]) -> CartesianProduct<'a> {
        CartesianProduct { lists, indices: vec![0; lists.len()], done: false }
    }
}

impl<'a> Iterator for CartesianProduct<'a> {
    type Item = Vec<Records>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        if self.lists.iter().any(Records::is_empty) {
            // a factor with no value produces no combination
            self.done = true;
            return None;
        }
        // the combination at the current indices — the single record of each
        // recordset (`slice(i, i + 1)`, a cheap `Records` clone)
        let item: Vec<Records> = self
            .lists
            .iter()
            .enumerate()
            .map(|(index, list)| list.slice(self.indices[index], Some(self.indices[index] + 1)))
            .collect();
        // advance the odometer
        for index in (0..self.indices.len()).rev() {
            self.indices[index] += 1;
            if self.indices[index] < self.lists[index].len() {
                return Some(item);
            }
            self.indices[index] = 0;
        }
        self.done = true;
        Some(item)
    }
}

method! {
    /// `_create_variant_ids(self)` (product_template.py:1104).
    pub(crate) async fn _create_variant_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self: return`
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        // Python: `self.env.flush_all()`
        recs.env().flush_all().await?;
        // Python: `Product = self.env["product.product"]`
        let product = recs.model("product.product");

        let mut variants_to_create: Vec<Value> = Vec::new();
        // Python: `variants_to_activate = Product; variants_to_unlink = Product`
        let mut variants_to_activate = product.browse(());
        let mut variants_to_unlink = product.browse(());
        // {tmpl_id: [(ptav_ids_frozenset, extra_uom_ids), ...]} to propagate to new variants
        let mut templates_extra_uom_ids: HashMap<i64, Vec<(Vec<i64>, Vec<Value>)>> = HashMap::new();

        for tmpl_id in recs.iter() {
            // Python: `lines_without_no_variants = tmpl_id.valid_product_template_attribute_line_ids._without_no_variant_attributes()`
            let valid_lines = tmpl_id.recs("valid_product_template_attribute_line_ids").await?;
            let lines_without_no_variants = ret_records(
                valid_lines.call("_without_no_variant_attributes", &[], &Object::new()).await?,
                &valid_lines,
                "_without_no_variant_attributes",
            )?;

            // Python: `all_variants = tmpl_id.with_context(active_test=False).product_variant_ids.sorted(lambda p: (p.active, -p.id))`
            let all_variants = tmpl_id
                .with_context(vals! {"active_test": false})
                .recs("product_variant_ids")
                .await?
                .sorted_by(
                    |p| async move {
                        let active = p.get("active").await?;
                        let neg_id = Value::from(-db_id(&p.id()?)?);
                        Ok(Value::Tuple(vec![active, neg_id]))
                    },
                    false,
                )
                .await?;

            let mut current_variants_to_create: Vec<Value> = Vec::new();
            // Python: `current_variants_to_activate = Product`
            let mut current_variants_to_activate = product.browse(());

            // adding an attribute with only one value should not recreate product
            // write this attribute on every product to make sure we don't lose them
            // Python: `single_value_lines = lines_without_no_variants.filtered(
            //          lambda ptal: len(ptal.product_template_value_ids._only_active()) == 1)`
            let single_value_lines = lines_without_no_variants
                .filtered(|ptal| {
                    Box::pin(async move {
                        let values = ptal.recs("product_template_value_ids").await?;
                        let only_active = ret_records(
                            values.call("_only_active", &[], &Object::new()).await?,
                            &values,
                            "_only_active",
                        )?;
                        Ok(only_active.len() == 1)
                    })
                })
                .await?;
            if !single_value_lines.is_empty() {
                // Writing product_template_attribute_value_ids below invalidates
                // price_extra, which triggers recompute of the stored lst_price
                // and wipes user-set overrides. Protect lst_price on variants
                // whose value diverges from the computed one (= manual override);
                // non-overridden variants are left to the recompute so they
                // correctly pick up the new ptav's price_extra.
                // Python: `overridden = all_variants.filtered(lambda v: v.lst_price != v.list_price + v.price_extra)`
                let overridden = all_variants
                    .filtered(|v| {
                        Box::pin(async move {
                            let lst_price = v.get("lst_price").await?;
                            let list_price = v.get("list_price").await?;
                            let price_extra = v.get("price_extra").await?;
                            let computed = Value::from(list_price.to_f64().unwrap_or(0.0) + price_extra.to_f64().unwrap_or(0.0));
                            Ok(!lst_price.py_eq(&computed))
                        })
                    })
                    .await?;
                // Python: `lst_price_field = self.env['product.product']._fields['lst_price']`
                let lst_price_field = product.class().get_field("lst_price")?.clone();
                // Python: `with self.env.protecting([lst_price_field], overridden):`
                recs.env()
                    .protecting(vec![(vec![lst_price_field], overridden)], || async {
                        for variant in all_variants.iter() {
                            // Python: `combination = variant.product_template_attribute_value_ids
                            //          | single_value_lines.product_template_value_ids._only_active()`
                            let ptavs = variant.recs("product_template_attribute_value_ids").await?;
                            let single_values = single_value_lines.recs("product_template_value_ids").await?;
                            let only_active = ret_records(
                                single_values.call("_only_active", &[], &Object::new()).await?,
                                &single_values,
                                "_only_active",
                            )?;
                            let combination = ptavs.union_one(&only_active)?;
                            // Do not add single value if the resulting combination would
                            // be invalid anyway.
                            // Python: `if (len(combination) == len(lines_without_no_variants)
                            //          and combination.attribute_line_id == lines_without_no_variants
                            //          and variant.product_template_attribute_value_ids != combination):`
                            let combination_lines = combination.recs("attribute_line_id").await?;
                            if combination.len() == lines_without_no_variants.len()
                                && combination_lines == lines_without_no_variants
                                && ptavs != combination
                            {
                                // Update only if necessary to prevent a cache invalidation
                                // Python: `variant.product_template_attribute_value_ids = combination`
                                variant
                                    .set("product_template_attribute_value_ids", rec_ids_value(&combination)?)
                                    .await?;
                            }
                        }
                        Ok(())
                    })
                    .await?;
            }

            // Set containing existing `product.template.attribute.value` combination
            // Python: `existing_variants = {variant.product_template_attribute_value_ids: variant
            //          for variant in all_variants}` — the port keys by the sorted ptav ids.
            let mut existing_variants: Vec<(Vec<i64>, Records)> = Vec::new();
            for variant in all_variants.iter() {
                let ptavs = variant.recs("product_template_attribute_value_ids").await?;
                existing_variants.push((ptav_key(&ptavs).await?, variant));
            }

            // Determine which product variants need to be created based on the attribute
            // configuration. If any attribute is set to generate variants dynamically, skip the
            // process.
            // Technical note: if there is no attribute, a variant is still created because
            // 'not any([])' and 'set([]) not in set([])' are True.
            // Python: `if not tmpl_id.has_dynamic_attributes():`
            let has_dynamic =
                ret_bool(tmpl_id.call("has_dynamic_attributes", &[], &Object::new()).await?, "has_dynamic_attributes")?;
            if !has_dynamic {
                // Iterator containing all possible `product.template.attribute.value` combination
                // The iterator is used to avoid MemoryError in case of a huge number of combination.
                // Python: `all_combinations = itertools.product(*[
                //          ptal.product_template_value_ids._only_active() for ptal in lines_without_no_variants])`
                let mut value_lists: Vec<Records> = Vec::new();
                for ptal in lines_without_no_variants.iter() {
                    let values = ptal.recs("product_template_value_ids").await?;
                    let only_active = ret_records(
                        values.call("_only_active", &[], &Object::new()).await?,
                        &values,
                        "_only_active",
                    )?;
                    value_lists.push(only_active);
                }
                // For each possible variant, create if it doesn't exist yet.
                // Python: `for combination in tmpl_id._filter_combinations_impossible_by_config(
                //          all_combinations, ignore_no_variant=True):`
                for combination_parts in CartesianProduct::new(&value_lists) {
                    // Python: `self.env['product.template.attribute.value'].concat(combination_tuple)`
                    let combination = recs.model("product.template.attribute.value").concat(combination_parts)?;
                    let key = ptav_key(&combination).await?;
                    match existing_variants.iter().find(|(existing_key, _)| *existing_key == key) {
                        // Python: `current_variants_to_activate += existing_variants[combination]`
                        Some((_, existing)) => {
                            current_variants_to_activate = current_variants_to_activate.concat_one(&existing)?;
                        }
                        None => {
                            // Python: `current_variants_to_create.append(tmpl_id._prepare_variant_values(combination))`
                            let vals = ret_value(
                                tmpl_id
                                    .call("_prepare_variant_values", &[rec_ids_value(&combination)?], &Object::new())
                                    .await?,
                                "_prepare_variant_values",
                            )?;
                            current_variants_to_create.push(vals);
                            // Python: `variant_limit = self.env['ir.config_parameter'].sudo().get_int(
                            //          'product.dynamic_variant_limit') or 1000`
                            let limit_value = ret_value(
                                recs.model("ir.config_parameter")
                                    .sudo(true)
                                    .call("get_int", &[v!("product.dynamic_variant_limit")], &Object::new())
                                    .await?,
                                "ir.config_parameter.get_int",
                            )?;
                            let variant_limit = limit_value.to_i64().filter(|limit| *limit != 0).unwrap_or(1000);
                            if current_variants_to_create.len() as i64 > variant_limit {
                                // Python: `raise UserError(_('The number of variants to generate is
                                //          above allowed limit. ...'))`
                                return Err(OdooError::user(
                                    "The number of variants to generate is above allowed limit. You \
                                     should either not generate variants for each combination or \
                                     generate them on demand from the sales order. To do so, open \
                                     the form view of attributes and change the mode of *Create \
                                     Variants*.",
                                ));
                            }
                        }
                    }
                }
                // Python: `variants_to_create += current_variants_to_create`
                variants_to_create.extend(current_variants_to_create.clone());
                // Python: `variants_to_activate += current_variants_to_activate`
                variants_to_activate = variants_to_activate.concat_one(&current_variants_to_activate)?;
            } else if !existing_variants.is_empty() {
                // Python: `elif existing_variants:`
                // Python: `variants_combinations = [variant.product_template_attribute_value_ids
                //          for variant in existing_variants.values()]`
                let mut combinations: Vec<Records> = Vec::new();
                for (_, variant) in &existing_variants {
                    combinations.push(variant.recs("product_template_attribute_value_ids").await?);
                }
                // Python: `current_variants_to_activate += Product.concat(existing_variants[possible_combination]
                //          for possible_combination in tmpl_id._filter_combinations_impossible_by_config(
                //          variants_combinations, ignore_no_variant=True))`
                let possible = super::exclusions::filter_combinations_by_config(&tmpl_id, combinations, true).await?;
                let mut kept: Vec<Records> = Vec::new();
                for combination in &possible {
                    let key = ptav_key(combination).await?;
                    if let Some((_, variant)) =
                        existing_variants.iter().find(|(existing_key, _)| *existing_key == key)
                    {
                        kept.push(variant.clone());
                    }
                }
                current_variants_to_activate = current_variants_to_activate.concat(kept)?;
                // Python: `variants_to_activate += current_variants_to_activate`
                variants_to_activate = variants_to_activate.concat_one(&current_variants_to_activate)?;
            }

            // Python: `variants_being_replaced = all_variants - current_variants_to_activate`
            let variants_being_replaced = all_variants.difference(&current_variants_to_activate)?;
            // Python: `if current_variants_to_create and variants_being_replaced:`
            if !current_variants_to_create.is_empty() && !variants_being_replaced.is_empty() {
                let mut extra_uom_mapping: Vec<(Vec<i64>, Vec<Value>)> = Vec::new();
                for variant in variants_being_replaced.iter() {
                    // Python: `if variant.extra_uom_ids:`
                    let extra_uom_ids = variant.recs("extra_uom_ids").await?;
                    if !extra_uom_ids.is_empty() {
                        // Python: `ptav_ids = frozenset(variant.product_template_attribute_value_ids.ids)`
                        let ptav_ids =
                            ptav_key(&variant.recs("product_template_attribute_value_ids").await?).await?;
                        let uom_ids = extra_uom_ids.ids().iter().map(Id::to_value).collect::<Vec<Value>>();
                        extra_uom_mapping.push((ptav_ids, uom_ids));
                    }
                }
                if !extra_uom_mapping.is_empty() {
                    templates_extra_uom_ids.insert(db_id(&tmpl_id.id()?)?, extra_uom_mapping);
                }
            }
            // Python: `variants_to_unlink += variants_being_replaced`
            variants_to_unlink = variants_to_unlink.concat_one(&variants_being_replaced)?;
        }

        if !variants_to_activate.is_empty() {
            // Only activate variants whose template is active
            // Python: `variants_to_activate.filtered(lambda v: v.product_tmpl_id.active).write({'active': True})`
            let active = variants_to_activate
                .filtered(|v| {
                    Box::pin(async move { Ok(v.recs("product_tmpl_id").await?.get("active").await?.is_truthy()) })
                })
                .await?;
            active.write(vals! {"active": true}).await?;
        }
        if !variants_to_create.is_empty() {
            // Python: `new_variants = Product.create(variants_to_create)`
            let vals_list = Vec::<Value>::from_value(&Value::from_vec(variants_to_create))?
                .into_iter()
                .map(|value| {
                    value
                        .as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("_create_variant_ids(): a vals entry is not a dict"))
                })
                .collect::<OdooResult<Vec<Object>>>()?;
            let new_variants = product.create(vals_list).await?;
            // Python: `extra_uom_mapping = templates_extra_uom_ids.get(new_variants[0].product_tmpl_id.id, [])`
            let first_tmpl_id =
                db_id(&new_variants.slice(0, Some(1)).recs("product_tmpl_id").await?.id()?)?;
            let extra_uom_mapping =
                templates_extra_uom_ids.get(&first_tmpl_id).cloned().unwrap_or_default();
            for new_variant in new_variants.iter() {
                // Python: `new_ptav_ids = frozenset(new_variant.product_template_attribute_value_ids.ids)`
                let new_ptav_ids =
                    ptav_key(&new_variant.recs("product_template_attribute_value_ids").await?).await?;
                // Python: `inherited_uom_ids = self.env['uom.uom']`
                let mut inherited_uom_ids = recs.model("uom.uom");
                for (old_ptav_ids, old_extra_uom_ids) in &extra_uom_mapping {
                    // Python: `if old_ptav_ids <= new_ptav_ids:` — old is a subset of new
                    if old_ptav_ids.iter().all(|id| new_ptav_ids.contains(id)) {
                        // Python: `inherited_uom_ids |= old_extra_uom_ids`
                        let old_uoms = inherited_uom_ids
                            .browse(old_extra_uom_ids.iter().filter_map(Value::as_i64).map(Id::Db).collect::<Vec<_>>());
                        inherited_uom_ids = inherited_uom_ids.concat_one(&old_uoms)?;
                    }
                }
                // Python: `if inherited_uom_ids: new_variant.extra_uom_ids = inherited_uom_ids`
                if !inherited_uom_ids.is_empty() {
                    new_variant.set("extra_uom_ids", rec_ids_value(&inherited_uom_ids)?).await?;
                }
            }
        }
        if !variants_to_unlink.is_empty() {
            // Python: `variants_to_unlink._unlink_or_archive()`
            variants_to_unlink.call("_unlink_or_archive", &[], &Object::new()).await?;
            // prevent change if exclusion deleted template by deleting last variant
            // Python: `if self.exists() != self: raise UserError(...)`
            if recs.exists().await? != *recs {
                return Err(OdooError::user(
                    "This configuration of product attributes, values, and exclusions would lead \
                     to no possible variant. Please archive or delete your product directly if \
                     intended.",
                ));
            }
        }
        for variant in variants_to_unlink.iter() {
            // Python: `combo_items_to_unlink = self.env['product.combo.item'].search([('product_id', '=', variant.id)])`
            let variant_id = Value::Int(db_id(&variant.id()?)?);
            let domain = Value::from_vec(vec![Value::from_vec(vec![
                Value::from("product_id"),
                Value::from("="),
                variant_id,
            ])]);
            let combo_item = recs.model("product.combo.item");
            let combo_items = ret_records(
                combo_item.call("search", &[domain], &Object::new()).await?,
                &combo_item,
                "product.combo.item.search",
            )?;
            // Unlink all combo items which reference unlinked variants.
            // Python: `combo_items_to_unlink.unlink()`
            combo_items.unlink().await?;
        }

        // prefetched o2m have to be reloaded (because of active_test)
        // (eg. product.template: product_variant_ids)
        // We can't rely on existing invalidate because of the savepoint
        // in _unlink_or_archive.
        // Python: `self.env.flush_all(); self.env.invalidate_all()`
        recs.env().flush_all().await?;
        recs.env().invalidate_all(true).await?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_prepare_variant_values(self, combination)` (product_template.py:1237).
    pub(crate) async fn _prepare_variant_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `'product_template_attribute_value_ids': [(6, 0, combination.ids)]`
        let combination_ids = super::shared::ids_of_value(&combination)
            .iter()
            .map(Id::to_value)
            .collect::<Vec<Value>>();
        let mut vals = Object::new();
        vals.insert("product_tmpl_id".to_string(), Value::Int(db_id(&recs.id()?)?));
        vals.insert(
            "product_template_attribute_value_ids".to_string(),
            Value::from_vec(vec![Value::from_vec(vec![Value::Int(6), Value::Int(0), Value::from_vec(combination_ids)])]),
        );
        vals.insert("active".to_string(), recs.get("active").await?);
        vals.insert("base_unit_count".to_string(), recs.get("base_unit_count").await?);
        Ok(Ret::Value(Value::Object(vals)))
    }
}

method! {
    /// `has_dynamic_attributes(self)` (product_template.py:1246): return
    /// whether this `product.template` has at least one dynamic attribute.
    ///
    /// - returns: True if at least one dynamic attribute, False otherwise
    pub(crate) async fn has_dynamic_attributes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `return any(a.create_variant == 'dynamic' for a in
        //          self.valid_product_template_attribute_line_ids.attribute_id)`
        let attributes = recs
            .recs("valid_product_template_attribute_line_ids")
            .await?
            .recs("attribute_id")
            .await?;
        for attribute in attributes.iter() {
            if attribute.get("create_variant").await?.py_eq(&Value::from("dynamic")) {
                return Ok(Ret::Value(v!(true)));
            }
        }
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_compute_valid_product_template_attribute_line_ids(self)`
    /// (product_template.py:1257), `@api.depends('attribute_line_ids.value_ids')`:
    /// a product template attribute line is considered valid if it has at
    /// least one possible value.
    ///
    /// Those with only one value are considered valid, even though they should
    /// not appear on the configurator itself (unless they have an is_custom
    /// value to input), indeed single value attributes can be used to filter
    /// products among others based on that attribute/value.
    pub(crate) async fn _compute_valid_product_template_attribute_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // Python: `record.valid_product_template_attribute_line_ids =
            //          record.attribute_line_ids.filtered(lambda ptal: ptal.value_ids)`
            let lines = record.recs("attribute_line_ids").await?;
            let valid = lines
                .filtered(|ptal| Box::pin(async move { Ok(ptal.get("value_ids").await?.is_truthy()) }))
                .await?;
            record.set("valid_product_template_attribute_line_ids", rec_ids_value(&valid)?).await?;
        }
        Ok(Ret::None)
    }
}
