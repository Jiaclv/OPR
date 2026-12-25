//! Port of `odoo/addons/product/models/product_template.py` lines 780-956
//! (unit product-mdl-product_template): the `load` data-import split, the
//! `create`/`write` overrides, `action_archive` and the `copy` that
//! duplicates the pricings, of `ProductTemplate`.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::shared::{db_id, id_or_false, ids_list, into_value, ret_object, ret_records};

/// Python: `any(message['type'] == 'error' for message in result['messages'])`.
fn has_error_message(result: &Object) -> bool {
    result
        .get("messages")
        .and_then(Value::as_slice)
        .map(|messages| {
            messages
                .iter()
                .any(|message| message.get("type").map(|t| t.py_eq(&Value::from("error"))).unwrap_or(false))
        })
        .unwrap_or(false)
}

method! {
    /// `load(self, fields, data)` (product_template.py:780), `@api.model`:
    /// data import for products depends on the presence of variants.
    /// If 'import_attribute_values' is present, then the product.template files
    /// will be created, followed by the product.product files. Everything is
    /// done from the same file.
    ///
    /// The required fields are always imported; however, other fields are
    /// imported when the product.product files are created.
    pub(crate) async fn load(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        let data: Vec<Value> = p.get("data", Vec::new())?;
        p.done()?;
        let fields_value = |fields: &[String]| {
            Value::from_vec(fields.iter().map(|field| Value::from(field.as_str())).collect::<Vec<_>>())
        };
        // Python: `if 'import_attribute_values' not in fields: return super().load(fields, data)`
        if !fields.iter().any(|field| field == "import_attribute_values") {
            return cx.call_super(recs, &[fields_value(&fields), Value::from_vec(data)], kwargs).await;
        }
        // Python: `column_no = fields.index('import_attribute_values')`
        let column_no = fields
            .iter()
            .position(|field| field == "import_attribute_values")
            .expect("checked above");
        let mut data_list_products: Vec<Value> = Vec::new();
        let mut data_list_templates: Vec<Value> = Vec::new();
        for values in &data {
            let Some(cell) = values.idx(column_no) else {
                return Err(OdooError::internal(
                    "load(): a data row has no cell at the import_attribute_values column",
                ));
            };
            // Python: `if values[column_no].strip():`
            if cell.to_string().trim().is_empty() {
                // Python: `values = list(values); values.pop(column_no)`
                let mut row = values.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
                if column_no < row.len() {
                    row.remove(column_no);
                }
                data_list_templates.push(Value::from_vec(row));
            } else {
                data_list_products.push(values.clone());
            }
        }
        let mut result: Object;
        if !data_list_templates.is_empty() {
            // Python: `template_fields = list(fields); template_fields.pop(column_no)`
            let mut template_fields = fields.clone();
            if column_no < template_fields.len() {
                template_fields.remove(column_no);
            }
            let ret = cx
                .call_super(recs, &[fields_value(&template_fields), Value::from_vec(data_list_templates)], kwargs)
                .await?;
            result = match ret {
                Ret::Value(result) => result
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("super().load() did not return a dict"))?,
                _ => return Err(OdooError::internal("super().load() did not return a dict")),
            };
            // Python: `if any(message['type'] == 'error' for message in result['messages']): return result`
            if has_error_message(&result) {
                return Ok(Ret::Value(Value::Object(result)));
            }
        } else {
            // Python: `result = {'ids': [], 'messages': [], 'nextrow': 0}`
            result = vals! {"ids": v!([]), "messages": v!([]), "nextrow": v!(0)};
        }
        if !data_list_products.is_empty() {
            // Python: `ProductProduct = self.env['product.product'].with_context(from_template_import=True)`
            let product_product =
                recs.model("product.product").with_context(vals! {"from_template_import": true});
            // Python: `result_product = ProductProduct.load(fields, data_list_products)`
            let result_product = ret_object(
                product_product
                    .call("load", &[fields_value(&fields), Value::from_vec(data_list_products)], &Object::new())
                    .await?,
                "product.product.load",
            )?;
            // Python: `if any(message['type'] == 'error' ...): return result_product`
            if has_error_message(&result_product) {
                return Ok(Ret::Value(Value::Object(result_product)));
            }
            // Python: `product_templates = ProductProduct.browse(result_product['ids']).product_tmpl_id`
            let product_ids = result_product.get("ids").cloned().unwrap_or(Value::Bool(false));
            let product_templates = product_product
                .browse(super::shared::int_ids_of_value(&product_ids))
                .recs("product_tmpl_id")
                .await?;
            // Python: `result['ids'].extend(product_templates.ids)`
            let mut result_ids = result
                .get("ids")
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            for id in product_templates.ids() {
                result_ids.push(Value::Int(db_id(id)?));
            }
            result.insert("ids".to_string(), Value::from_vec(result_ids));
            // Python: `result['messages'].extend(result_product['messages'])`
            let mut result_messages = result
                .get("messages")
                .and_then(Value::as_slice)
                .map(<[Value]>::to_vec)
                .unwrap_or_default();
            result_messages.extend(
                result_product
                    .get("messages")
                    .and_then(Value::as_slice)
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default(),
            );
            result.insert("messages".to_string(), Value::from_vec(result_messages));
            // Python: `result['nextrow'] = result.get('nextrow', 0) + result_product.get('nextrow', 0)`
            let nextrow = result.get("nextrow").and_then(Value::to_i64).unwrap_or(0)
                + result_product.get("nextrow").and_then(Value::to_i64).unwrap_or(0);
            result.insert("nextrow".to_string(), Value::from(nextrow));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `create(self, vals_list)` (product_template.py:828), `@api.model_create_multi`:
    /// store the initial standard price in order to be able to retrieve the
    /// cost of a product template for a given date.
    pub(crate) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        // Python: `templates = super().create(vals_list)`
        let templates = match cx.call_super(recs, &[Value::from_vec(vals_list.clone())], kwargs).await? {
            Ret::Records(templates) => templates,
            _ => return Err(OdooError::internal("super().create() did not return a recordset")),
        };
        // Python: `if self.env.context.get("create_product_product", True):`
        if recs.env().context().get("create_product_product").map_or(true, Value::is_truthy) {
            // Python: `templates.with_context(with_warning_too_many_combination=True)._create_variant_ids()`
            templates
                .with_context(vals! {"with_warning_too_many_combination": true})
                .call("_create_variant_ids", &[], &Object::new())
                .await?;
        }
        // Python: `related_vals = {}` per template — the related field names of
        // `_get_related_fields_variant_template`.
        let related_fields = into_value(
            recs.call("_get_related_fields_variant_template", &[], &Object::new()).await?,
        );
        let related_field_names = Vec::<String>::from_value(&related_fields)?;
        // This is needed to set given values to first variant after creation
        // Python: `for template, vals in zip(templates, vals_list):`
        for (template, vals_value) in templates.iter().zip(vals_list.iter()) {
            let vals = vals_value
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("create(): a vals entry is not a dict"))?;
            let mut related_vals = Object::new();
            for field_name in &related_field_names {
                // Python: `if vals.get(field_name) and not template[field_name]:`
                if let Some(value) = vals.get(field_name) {
                    if value.is_truthy() && !template.get(field_name).await?.is_truthy() {
                        related_vals.insert(field_name.clone(), value.clone());
                    }
                }
            }
            // Python: `if related_vals: template.write(related_vals)`
            if !related_vals.is_empty() {
                template.write(related_vals).await?;
            }
        }
        // Python: `if any('barcode' in vals or 'company_id' in vals for vals in vals_list):`
        if vals_list.iter().any(|vals| {
            vals.get("barcode").is_some() || vals.get("company_id").is_some()
        }) {
            templates.call("_check_barcode_uniqueness", &[], &Object::new()).await?;
        }
        Ok(Ret::Records(templates))
    }
}

method! {
    /// `write(self, vals)` (product_template.py:848).
    pub(crate) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // Python: `if 'uom_id' in vals:`
        if vals.contains_key("uom_id") {
            let uom_id = vals.get("uom_id").cloned().unwrap_or(Value::Bool(false));
            // Python: `products = self.filtered(lambda template: template.uom_id.id != vals['uom_id']).product_variant_ids`
            let products = recs
                .filtered(|template| {
                    let uom_id = uom_id.clone();
                    Box::pin(async move {
                        let template_uom = template.recs("uom_id").await?;
                        Ok(!id_or_false(&template_uom)?.py_eq(&uom_id))
                    })
                })
                .await?
                .recs("product_variant_ids")
                .await?;
            // Python: `products.sudo().with_context(skip_uom_conversion=True)._update_uom(vals['uom_id'])`
            products
                .sudo(true)
                .with_context(vals! {"skip_uom_conversion": true})
                .call("_update_uom", &[uom_id.clone()], &Object::new())
                .await?;
        }
        // Python: `res = super().write(vals)`
        let res = cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;
        // Python: `if (self.env.context.get("create_product_product", True) and 'attribute_line_ids' in vals)
        //          or (vals.get('active') and len(self.product_variant_ids) == 0):`
        let create_product_product =
            recs.env().context().get("create_product_product").map_or(true, Value::is_truthy);
        let attribute_lines_touched = vals.contains_key("attribute_line_ids");
        let activating_empty = vals.get("active").map(Value::is_truthy).unwrap_or(false)
            && recs.recs("product_variant_ids").await?.is_empty();
        if (create_product_product && attribute_lines_touched) || activating_empty {
            // Python: `self.with_context(with_warning_too_many_combination=True)._create_variant_ids()`
            recs.with_context(vals! {"with_warning_too_many_combination": true})
                .call("_create_variant_ids", &[], &Object::new())
                .await?;
        }
        // Python: `if 'active' in vals and not vals.get('active'):`
        if vals.contains_key("active") && !vals.get("active").map(Value::is_truthy).unwrap_or(false) {
            // Python: `self.with_context(active_test=False).mapped('product_variant_ids').write({'active': vals.get('active')})`
            let variants = recs.with_context(vals! {"active_test": false}).mapped_recs("product_variant_ids").await?;
            let active = vals.get("active").cloned().unwrap_or(Value::Bool(false));
            variants.write(vals! {"active": active}).await?;
        }
        // Python: `if 'image_1920' in vals:`
        if vals.contains_key("image_1920") {
            // Python: `self.env['product.product'].invalidate_model(['image_1920', ..., 'can_image_1024_be_zoomed'])`
            recs.model("product.product")
                .invalidate_model(
                    Some(&[
                        "image_1920",
                        "image_1024",
                        "image_512",
                        "image_256",
                        "image_128",
                        "can_image_1024_be_zoomed",
                    ]),
                    true,
                )
                .await?;
        }
        for product_template in recs.iter() {
            // Python: `if "type" in vals and vals.get("type") != "combo": product_template.combo_ids = False`
            let leaving_combo = vals.contains_key("type")
                && !vals.get("type").map(|t| t.py_eq(&Value::from("combo"))).unwrap_or(false);
            if leaving_combo {
                product_template.set("combo_ids", false).await?;
            }
        }
        // Python: `if 'barcode' in vals or 'company_id' in vals: self._check_barcode_uniqueness()`
        if vals.contains_key("barcode") || vals.contains_key("company_id") {
            recs.call("_check_barcode_uniqueness", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

method! {
    /// `action_archive(self)` (product_template.py:873).
    pub(crate) async fn action_archive(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `combo_items = self.env['product.combo.item'].search([('product_id', 'in', self.product_variant_ids.ids)])`
        let variants_ids = ids_list(&recs.recs("product_variant_ids").await?)?;
        let domain = Value::from_vec(vec![Value::from_vec(vec![
            Value::from("product_id"),
            Value::from("in"),
            variants_ids,
        ])]);
        let combo_item = recs.model("product.combo.item");
        let combo_items = ret_records(
            combo_item.call("search", &[domain], &Object::new()).await?,
            &combo_item,
            "product.combo.item.search",
        )?;
        if !combo_items.is_empty() {
            // Python: `combo_names = ', '.join(combo_items.combo_id.mapped('name'))`
            let names = combo_items.recs("combo_id").await?.mapped("name").await?;
            let combo_names = names.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
            // Python: `raise UserError(_("You cannot archive a product that is part of a combo. "
            //          "Please remove it from the following combos first: %s", combo_names))`
            return Err(OdooError::user(format!(
                "You cannot archive a product that is part of a combo. Please remove it from the \
                 following combos first: {combo_names}",
            )));
        }
        // Python: `return super().action_archive()`
        cx.call_super(recs, args, kwargs).await
    }
}

/// The `get_combination_key` closure of `copy` (product_template.py:923): the
/// Python `frozenset` of `(attribute_line_ids.index(ptav.attribute_line_id.id),
/// ptav.product_attribute_value_id.id)` pairs, ordered (and deduplicated, like
/// the set) to key the maps deterministically.
async fn get_combination_key(variant: &Records, attribute_line_ids: &[i64]) -> OdooResult<Vec<(i64, i64)>> {
    let mut pairs: Vec<(i64, i64)> = Vec::new();
    let ptavs = variant.recs("product_template_variant_value_ids").await?;
    for ptav in ptavs.iter() {
        let line_id = db_id(&ptav.recs("attribute_line_id").await?.id()?)?;
        // Python: `attribute_line_ids.index(...)` raises `ValueError` when absent
        let Some(index) = attribute_line_ids.iter().position(|id| *id == line_id) else {
            return Err(OdooError::internal(
                "get_combination_key(): the attribute line is not in the given line ids",
            ));
        };
        let value_id = db_id(&ptav.recs("product_attribute_value_id").await?.id()?)?;
        pairs.push((index as i64, value_id));
    }
    pairs.sort();
    pairs.dedup();
    Ok(pairs)
}

method! {
    /// `copy(self, default=None)` (product_template.py:884).
    pub(crate) async fn copy(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Value> = p.opt("default")?;
        p.done()?;
        // Python: `copied_tmpls = super().copy(default)`
        let super_args: Vec<Value> = default.clone().into_iter().collect();
        let copied_tmpls = match cx.call_super(recs, &super_args, kwargs).await? {
            Ret::Records(records) => records,
            _ => return Err(OdooError::internal("super().copy() did not return a recordset")),
        };
        if recs.len() != copied_tmpls.len() {
            // Python: `zip(self, copied_tmpls, strict=True)` raises for different lengths
            return Err(OdooError::internal(
                "copy(): zip(self, copied_tmpls, strict=True) failed (different lengths)",
            ));
        }
        for (template, template_copy) in recs.iter().zip(copied_tmpls.iter()) {
            // Since we don't copy the product template attribute values, we need to match the extra
            // prices.
            // Python: `for ptav, copied_ptav in zip(template.attribute_line_ids.product_template_value_ids,
            //          template_copy.attribute_line_ids.product_template_value_ids):`
            let ptavs = template.recs("attribute_line_ids").await?.recs("product_template_value_ids").await?;
            let copied_ptavs = template_copy
                .recs("attribute_line_ids")
                .await?
                .recs("product_template_value_ids")
                .await?;
            for (ptav, copied_ptav) in ptavs.iter().zip(copied_ptavs.iter()) {
                // Python: `if not ptav.price_extra: continue`
                let price_extra = ptav.get("price_extra").await?;
                if !price_extra.is_truthy() {
                    continue;
                }
                // security check
                // Python: `if ptav.attribute_id == copied_ptav.attribute_id
                //          and ptav.product_attribute_value_id == copied_ptav.product_attribute_value_id:`
                let same_attribute = ptav.recs("attribute_id").await? == copied_ptav.recs("attribute_id").await?;
                let same_value =
                    ptav.recs("product_attribute_value_id").await? == copied_ptav.recs("product_attribute_value_id").await?;
                if same_attribute && same_value {
                    copied_ptav.set("price_extra", price_extra).await?;
                }
            }

            // Python: `if template.company_id != template_copy.company_id: continue`
            // Don't duplicate pricings when the copy belongs to another company to
            // avoid multi-company issues.
            if template.recs("company_id").await? != template_copy.recs("company_id").await? {
                continue;
            }

            // Force the order to be on id, since the others keys will have the same value/order
            // This guarantees the order of the copied pricings is the same as the original ones
            // regardless of the 'id desc' in the _order of product.pricelist.item model.
            // Do not rely on the x2m field to pricelist rules as it only holds fixed rules.
            // Python: `template_pricings = self.env['product.pricelist.item'].search(
            //          [('product_tmpl_id', '=', template.id)], order="id")`
            let pricelist_item = recs.model("product.pricelist.item");
            let mut kw = Object::new();
            kw.insert("order".to_string(), v!("id"));
            let template_id = Value::Int(db_id(&template.id()?)?);
            let domain = Value::from_vec(vec![Value::from_vec(vec![
                Value::from("product_tmpl_id"),
                Value::from("="),
                template_id,
            ])]);
            let template_pricings = ret_records(
                pricelist_item.call("search", &[domain], &kw).await?,
                &pricelist_item,
                "product.pricelist.item.search",
            )?;

            // Duplicate template rules
            // Python: `variant_specific_pricings = template_pricings.filtered('product_id')`
            let variant_specific_pricings = template_pricings.filtered_field("product_id").await?;
            // Python: `(template_pricings - variant_specific_pricings).copy({'product_tmpl_id': template_copy.id})`
            let template_rules = template_pricings.difference(&variant_specific_pricings)?;
            if !template_rules.is_empty() {
                let copy_vals = vals! {"product_tmpl_id": id_or_false(&template_copy)?};
                template_rules.call("copy", &[Value::Object(copy_vals)], &Object::new()).await?;
            }

            // Duplicate variant-specific rules
            // Python: `if variant_specific_pricings:`
            if !variant_specific_pricings.is_empty() {
                // Python: `template_copy_line_ids = template_copy.attribute_line_ids.ids`
                let template_copy_line_ids = template_copy.recs("attribute_line_ids").await?.int_ids()?;
                let mut copy_variant_by_attribute_combo: HashMap<Vec<(i64, i64)>, i64> = HashMap::new();
                for variant in template_copy.recs("product_variant_ids").await?.iter() {
                    let key = get_combination_key(&variant, &template_copy_line_ids).await?;
                    copy_variant_by_attribute_combo.insert(key, db_id(&variant.id()?)?);
                }

                // Python: `template_line_ids = template.attribute_line_ids.ids`
                let template_line_ids = template.recs("attribute_line_ids").await?.int_ids()?;
                let mut variant_mapping: HashMap<i64, i64> = HashMap::new();
                for variant in template.recs("product_variant_ids").await?.iter() {
                    let key = get_combination_key(&variant, &template_line_ids).await?;
                    if let Some(&copied_variant_id) = copy_variant_by_attribute_combo.get(&key) {
                        variant_mapping.insert(db_id(&variant.id()?)?, copied_variant_id);
                    }
                }

                // Python: `for product_id, pricings in variant_specific_pricings.grouped(
                //          lambda pricing: pricing.product_id.id).items():`
                let grouped = variant_specific_pricings
                    .grouped(|pricing| async move { pricing.get("product_id").await })
                    .await?;
                for (product_key, (_product_value, pricings)) in grouped {
                    // the grouped keys are the JSON strings of `pricing.product_id.id`
                    let Ok(product_id) = product_key.parse::<i64>() else { continue };
                    if !variant_mapping.contains_key(&product_id) {
                        // Pricings of inactive variants should not be copied
                        // (removed combinations, archived products ...)
                        continue;
                    }
                    let copied_variant_id = variant_mapping.get(&product_id).copied().unwrap_or_default();
                    // Python: `pricings.sudo().copy({'product_tmpl_id': template_copy.id,
                    //          'product_id': variant_mapping.get(product_id),})`
                    let copy_vals = vals! {
                        "product_tmpl_id": id_or_false(&template_copy)?,
                        "product_id": copied_variant_id,
                    };
                    pricings.sudo(true).call("copy", &[Value::Object(copy_vals)], &Object::new()).await?;
                }
            }
        }
        Ok(Ret::Records(copied_tmpls))
    }
}
