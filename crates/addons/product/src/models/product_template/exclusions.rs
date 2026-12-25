//! Port of `odoo/addons/product/models/product_template.py` lines 1269-1479
//! (unit product-mdl-product_template): the attribute exclusions machinery of
//! `ProductTemplate` — the possible variants, the exclusions of a product and
//! their completion with the inverse exclusions, the combination filter by
//! attribute configuration and the combination possibility checks.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::shared::{db_id, ids_of_value, into_value, rec_ids_value, ret_bool, ret_records, ret_value};
use super::variants::ptav_key;

/// The `{ptav_id: [excluded ids]}` dict of `_get_own_attribute_exclusions`:
/// the port keeps it as ordered `(id, ids)` pairs (a Python dict preserves its
/// insertion order).
type ExclusionMap = Vec<(i64, Vec<i64>)>;

/// The `exclusions` parameter/return of the dynamic calls: a dict keyed by the
/// decimal string of the ptav id.
fn exclusion_pairs_from_value(value: &Value) -> OdooResult<ExclusionMap> {
    let object = value
        .as_object()
        .ok_or_else(|| OdooError::internal("the exclusions must be a dict keyed by ptav id"))?;
    let mut pairs = Vec::with_capacity(object.len());
    for (key, list) in object {
        let key_id: i64 = key
            .parse()
            .map_err(|_| OdooError::internal(format!("invalid exclusion key {key:?} (a ptav id)")))?;
        let ids = list
            .as_slice()
            .map(|items| items.iter().filter_map(Value::as_i64).collect::<Vec<_>>())
            .unwrap_or_default();
        pairs.push((key_id, ids));
    }
    Ok(pairs)
}

/// The `Value` of an exclusion map (the dict a dynamic call carries).
fn exclusion_object(pairs: &ExclusionMap) -> Object {
    let mut object = Object::new();
    for (key, ids) in pairs {
        object.insert(key.to_string(), Value::from_vec(ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()));
    }
    object
}

/// The body of `_get_own_attribute_exclusions` (product_template.py:1336):
/// exclusions coming from the current template. Dictionnary, each product
/// template attribute value is a key, and for each of them the value is an
/// array with the other ptav that they exclude (empty if no exclusion).
async fn own_attribute_exclusions(tmpl_id: &Records, combination_ids: Option<&[i64]>) -> OdooResult<ExclusionMap> {
    tmpl_id.ensure_one()?;
    // Python: `product_template_attribute_values = self.valid_product_template_attribute_line_ids.product_template_value_ids`
    let values = tmpl_id
        .recs("valid_product_template_attribute_line_ids")
        .await?
        .recs("product_template_value_ids")
        .await?;
    let mut result: ExclusionMap = Vec::new();
    for ptav in values.iter() {
        let ptav_id = db_id(&ptav.id()?)?;
        // Python: `if ptav.ptav_active or combination_ids and ptav.id in combination_ids:`
        let active = ptav.get("ptav_active").await?.is_truthy();
        let in_combination =
            combination_ids.map(|ids| ids.contains(&ptav_id)).unwrap_or(false);
        if active || in_combination {
            // Python: `if exclusions := ptav.excluded_value_ids:`
            let excluded = ptav.recs("excluded_value_ids").await?;
            if !excluded.is_empty() {
                // Python: `result[ptav.id] = exclusions.filtered(lambda x: x.ptav_active).ids`
                let filtered = excluded
                    .filtered(|x| Box::pin(async move { Ok(x.get("ptav_active").await?.is_truthy()) }))
                    .await?;
                result.push((ptav_id, filtered.int_ids()?));
            } else {
                result.push((ptav_id, Vec::new()));
            }
        }
    }
    Ok(result)
}

/// The body of `_complete_inverse_exclusions` (product_template.py:1321): will
/// complete the dictionnary of exclusions with their respective inverse
/// e.g: Black excludes XL and L -> XL excludes Black -> L excludes Black.
fn complete_inverse_exclusions(exclusions: ExclusionMap) -> ExclusionMap {
    let mut result = exclusions.clone(); // Python: `deepcopy(exclusions)`
    for (key, value) in &exclusions {
        for exclusion in value {
            // Python: `if exclusion not in result: result[exclusion] = [key]`
            let Some(position) = result.iter().position(|(result_key, _)| result_key == exclusion) else {
                result.push((*exclusion, vec![*key]));
                continue;
            };
            // Python: `elif key not in result[exclusion]: result[exclusion].append(key)`
            let (_, list) = &mut result[position];
            if !list.contains(key) {
                list.push(*key);
            }
        }
    }
    result
}

/// The body of `_get_mapped_attribute_names` (product_template.py:1357): the
/// name of every attribute values based on their id, used to explain in the
/// interface why that combination is not available (e.g: Not available with
/// Color: Black).
///
/// It contains both attribute value names from this product and from
/// the parent combination if provided.
async fn mapped_attribute_names_value(tmpl_id: &Records) -> OdooResult<Value> {
    tmpl_id.ensure_one()?;
    // Python: `all_product_attribute_values = self.valid_product_template_attribute_line_ids.product_template_value_ids`
    let values = tmpl_id
        .recs("valid_product_template_attribute_line_ids")
        .await?
        .recs("product_template_value_ids")
        .await?;
    let mut names = Object::new();
    for attribute_value in values.iter() {
        // Python: `{attribute_value.id: attribute_value.display_name}`
        names.insert(db_id(&attribute_value.id()?)?.to_string(), attribute_value.get("display_name").await?);
    }
    Ok(Value::Object(names))
}

/// The body of `_filter_combinations_impossible_by_config`
/// (product_template.py:1373): filter the given combinations according to the
/// config of attributes on the template, returning the possible ones (the
/// Python method is a generator; see the status file).
pub(crate) async fn filter_combinations_by_config(
    tmpl_id: &Records,
    combinations: Vec<Records>,
    ignore_no_variant: bool,
) -> OdooResult<Vec<Records>> {
    tmpl_id.ensure_one()?;
    // Python: `attribute_lines = self.valid_product_template_attribute_line_ids`
    let attribute_lines = tmpl_id.recs("valid_product_template_attribute_line_ids").await?;
    // Python: `attribute_lines_active_values = attribute_lines.product_template_value_ids._only_active()`
    let active_values_recs = attribute_lines.recs("product_template_value_ids").await?;
    let attribute_lines_active_values = ret_records(
        active_values_recs.call("_only_active", &[], &Object::new()).await?,
        &active_values_recs,
        "_only_active",
    )?;
    // Python: `if ignore_no_variant: attribute_lines = attribute_lines._without_no_variant_attributes()`
    let attribute_lines = if ignore_no_variant {
        ret_records(
            attribute_lines.call("_without_no_variant_attributes", &[], &Object::new()).await?,
            &attribute_lines,
            "_without_no_variant_attributes",
        )?
    } else {
        attribute_lines
    };
    // Python: `attribute_lines_without_multi = attribute_lines.filtered(
    //          lambda l: l.attribute_id.display_type != 'multi')`
    let attribute_lines_without_multi = attribute_lines
        .filtered(|l| {
            Box::pin(async move {
                Ok(!l.recs("attribute_id").await?.get("display_type").await?.py_eq(&Value::from("multi")))
            })
        })
        .await?;
    // Python: `exclusions = self._get_own_attribute_exclusions()`
    let exclusions = own_attribute_exclusions(tmpl_id, None).await?;
    let mut result = Vec::new();
    for combination in combinations {
        // Python: `combination_without_multi = combination.filtered(
        //          lambda l: l.attribute_line_id.attribute_id.display_type != 'multi')`
        let combination_without_multi = combination
            .filtered(|l| {
                Box::pin(async move {
                    Ok(!l
                        .recs("attribute_line_id")
                        .await?
                        .recs("attribute_id")
                        .await?
                        .get("display_type")
                        .await?
                        .py_eq(&Value::from("multi")))
                })
            })
            .await?;
        // number of attribute values passed is different than the
        // configuration of attributes on the template
        // Python: `if len(combination_without_multi) != len(attribute_lines_without_multi): continue`
        if combination_without_multi.len() != attribute_lines_without_multi.len() {
            continue;
        }
        // combination has different attributes than the ones configured on the template
        // Python: `if attribute_lines_without_multi != combination_without_multi.attribute_line_id: continue`
        if attribute_lines_without_multi != combination_without_multi.recs("attribute_line_id").await? {
            continue;
        }
        // combination has different values than the ones configured on the template
        // Python: `if not (attribute_lines_active_values >= combination): continue` — the
        // `>=` is the recordset superset test.
        let mut is_subset = true;
        for record in combination.iter() {
            if !attribute_lines_active_values.contains(&record)? {
                is_subset = false;
                break;
            }
        }
        if !is_subset {
            continue;
        }
        if !exclusions.is_empty() {
            // exclude if the current value is in an exclusion,
            // and the value excluding it is also in the combination
            // Python: `combination_ids = set(combination.ids)`
            let combination_ids: std::collections::HashSet<i64> = combination.int_ids()?.into_iter().collect();
            // Python: `combination_excluded_ids = set(itertools.chain(*[exclusions.get(ptav_id)
            //          for ptav_id in combination.ids]))` — a ptav id missing from the
            // exclusions (an inactive value) contributes nothing.
            let mut combination_excluded_ids: std::collections::HashSet<i64> = std::collections::HashSet::new();
            for ptav_id in combination.int_ids()? {
                if let Some((_, excluded)) = exclusions.iter().find(|(key, _)| *key == ptav_id) {
                    for excluded_id in excluded {
                        combination_excluded_ids.insert(*excluded_id);
                    }
                }
            }
            // Python: `if combination_ids & combination_excluded_ids: continue`
            if combination_ids.intersection(&combination_excluded_ids).next().is_some() {
                continue;
            }
        }
        result.push(combination);
    }
    Ok(result)
}

method! {
    /// `_get_possible_variants(self)` (product_template.py:1269): return the
    /// existing variants that are possible.
    ///
    /// For dynamic attributes, it will only return the variants that have been
    /// created already.
    ///
    /// If there are a lot of variants, this method might be slow. Even if there
    /// aren't too many variants, for performance reasons, do not call this
    /// method in a loop over the product templates.
    ///
    /// Therefore this method has a very restricted reasonable use case and you
    /// should strongly consider doing things differently if you consider using
    /// this method.
    ///
    /// - returns: the existing variants that are possible.
    pub(crate) async fn _get_possible_variants(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `return self.product_variant_ids.filtered(lambda p: p._is_variant_possible())`
        let variants = recs.recs("product_variant_ids").await?;
        let possible = variants
            .filtered(|p| {
                Box::pin(async move {
                    Ok(into_value(p.call("_is_variant_possible", &[], &Object::new()).await?).is_truthy())
                })
            })
            .await?;
        Ok(Ret::Records(possible))
    }
}

method! {
    /// `_get_attribute_exclusions(self, combination_ids=None)`
    /// (product_template.py:1289): return the list of attribute exclusions of
    /// a product.
    ///
    /// - param combination_ids: The combination of the product, as a list of
    ///   `product.template.attribute.value` ids.
    ///
    /// - returns: dict of exclusions
    ///   - exclusions: from this product itself
    ///   - archived_combinations: list of archived combinations
    ///   - mapped_attribute_names: the name of every attribute values based on their id,
    ///     used to explain in the interface why that combination is not available
    ///     (e.g: Not available with Color: Black)
    pub(crate) async fn _get_attribute_exclusions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination_ids: Option<Vec<i64>> = p.opt("combination_ids")?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `archived_products = self.with_context(active_test=False).product_variant_ids.filtered(
        //          lambda l: not l.active)`
        let archived_products = recs
            .with_context(vals! {"active_test": false})
            .recs("product_variant_ids")
            .await?
            .filtered(|l| Box::pin(async move { Ok(!l.get("active").await?.is_truthy()) }))
            .await?;
        // Python: `active_combinations = set(tuple(product.product_template_attribute_value_ids.ids)
        //          for product in self.product_variant_ids)`
        let mut active_combinations: Vec<Vec<i64>> = Vec::new();
        for product in recs.recs("product_variant_ids").await?.iter() {
            let key = ptav_key(&product.recs("product_template_attribute_value_ids").await?).await?;
            if !active_combinations.contains(&key) {
                active_combinations.push(key);
            }
        }
        // Python: `'exclusions': self._complete_inverse_exclusions(
        //          self._get_own_attribute_exclusions(combination_ids=combination_ids))`
        let own = own_attribute_exclusions(recs, combination_ids.as_deref()).await?;
        let completed = complete_inverse_exclusions(own);
        // Python: `'archived_combinations': list(set(tuple(product.product_template_attribute_value_ids.ids)
        //          for product in archived_products if product.product_template_attribute_value_ids and all(
        //          ptav.ptav_active or combination_ids and ptav.id in combination_ids
        //          for ptav in product.product_template_attribute_value_ids)) - active_combinations)`
        let mut archived_combinations: Vec<Vec<i64>> = Vec::new();
        for product in archived_products.iter() {
            let ptavs = product.recs("product_template_attribute_value_ids").await?;
            if ptavs.is_empty() {
                continue;
            }
            let mut all_usable = true;
            for ptav in ptavs.iter() {
                let ptav_active = ptav.get("ptav_active").await?.is_truthy();
                let ptav_id = db_id(&ptav.id()?)?;
                let in_combination = combination_ids
                    .as_deref()
                    .map(|ids| ids.contains(&ptav_id))
                    .unwrap_or(false);
                if !(ptav_active || in_combination) {
                    all_usable = false;
                    break;
                }
            }
            if !all_usable {
                continue;
            }
            let key = ptav_key(&ptavs).await?;
            if !archived_combinations.contains(&key) {
                archived_combinations.push(key);
            }
        }
        archived_combinations.retain(|key| !active_combinations.contains(key));
        let archived_combinations = archived_combinations
            .into_iter()
            .map(|key| Value::from_vec(key.into_iter().map(Value::Int).collect::<Vec<_>>()))
            .collect::<Vec<Value>>();
        let mut result = Object::new();
        result.insert("exclusions".to_string(), Value::Object(exclusion_object(&completed)));
        result.insert("archived_combinations".to_string(), Value::from_vec(archived_combinations));
        result.insert("mapped_attribute_names".to_string(), mapped_attribute_names_value(recs).await?);
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_complete_inverse_exclusions(self, exclusions)` (product_template.py:1321),
    /// `@api.model`: will complete the dictionnary of exclusions with their
    /// respective inverse e.g: Black excludes XL and L -> XL excludes Black ->
    /// L excludes Black.
    pub(crate) async fn _complete_inverse_exclusions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let exclusions: Value = p.get("exclusions", Value::Null)?;
        p.done()?;
        let pairs = exclusion_pairs_from_value(&exclusions)?;
        let completed = complete_inverse_exclusions(pairs);
        Ok(Ret::Value(Value::Object(exclusion_object(&completed))))
    }
}

method! {
    /// `_get_own_attribute_exclusions(self, combination_ids=None)`
    /// (product_template.py:1336): get exclusions coming from the current
    /// template.
    ///
    /// - param combination_ids: The combination of the product, as a list of
    ///   `product.template.attribute.value` ids.
    ///   Dictionnary, each product template attribute value is a key, and for
    ///   each of them the value is an array with the other ptav that they
    ///   exclude (empty if no exclusion).
    pub(crate) async fn _get_own_attribute_exclusions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination_ids: Option<Vec<i64>> = p.opt("combination_ids")?;
        p.done()?;
        let pairs = own_attribute_exclusions(recs, combination_ids.as_deref()).await?;
        Ok(Ret::Value(Value::Object(exclusion_object(&pairs))))
    }
}

method! {
    /// `_get_mapped_attribute_names(self)` (product_template.py:1357).
    pub(crate) async fn _get_mapped_attribute_names(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(mapped_attribute_names_value(recs).await?))
    }
}

method! {
    /// `_filter_combinations_impossible_by_config(self, combination_tuples,
    /// ignore_no_variant=False)` (product_template.py:1373): filter
    /// combination_tuples according to the config of attributes on the
    /// template.
    ///
    /// The Python method is a generator over the combinations; through the
    /// calling convention the port receives the combination tuples as arrays of
    /// ptav ids and returns the possible combinations as arrays of ids (see
    /// the status file).
    pub(crate) async fn _filter_combinations_impossible_by_config(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination_tuples: Vec<Value> = p.get("combination_tuples", Vec::new())?;
        let ignore_no_variant: bool = p.get("ignore_no_variant", false)?;
        p.done()?;
        let ptav_model = recs.model("product.template.attribute.value");
        let combinations = combination_tuples
            .iter()
            .map(|tuple| ptav_model.browse(ids_of_value(tuple)))
            .collect::<Vec<_>>();
        let filtered = filter_combinations_by_config(recs, combinations, ignore_no_variant).await?;
        let result = filtered
            .iter()
            .map(rec_ids_value)
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_is_combination_possible_by_config(self, combination,
    /// ignore_no_variant=False)` (product_template.py:1410): return whether the
    /// given combination is possible according to the config of attributes on
    /// the template.
    ///
    /// - param combination: the combination to check for possibility
    /// - param ignore_no_variant: whether no_variant attributes should be ignored
    /// - returns: wether the given combination is possible according to the config of attributes on the template
    pub(crate) async fn _is_combination_possible_by_config(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        let ignore_no_variant: bool = p.get("ignore_no_variant", false)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `return isinstance(next(self._filter_combinations_impossible_by_config(
        //          [combination], ignore_no_variant), False), models.BaseModel)`
        // — Returns False on StopIteration. Empty combination should return True.
        let combination_recs = recs.browse(ids_of_value(&combination));
        let filtered = filter_combinations_by_config(recs, vec![combination_recs], ignore_no_variant).await?;
        Ok(Ret::Value(Value::from(!filtered.is_empty())))
    }
}

method! {
    /// `_is_combination_possible(self, combination, ignore_no_variant=False)`
    /// (product_template.py:1426): the combination is possible if it is not
    /// excluded by any rule coming from the current template, and there should
    /// not be any archived variant with the exact same combination.
    ///
    /// If the template does not have any dynamic attribute, the combination
    /// is also not possible if the matching variant has been deleted.
    ///
    /// Moreover the attributes of the combination must excatly match the
    /// attributes allowed on the template.
    ///
    /// - param combination: the combination to check for possibility
    /// - param ignore_no_variant: whether no_variant attributes should be ignored
    /// - returns: whether the combination is possible
    pub(crate) async fn _is_combination_possible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        let ignore_no_variant: bool = p.get("ignore_no_variant", false)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `if not self._is_combination_possible_by_config(combination, ignore_no_variant): return False`
        let possible = ret_bool(
            recs.call(
                "_is_combination_possible_by_config",
                &[combination.clone()],
                &vals! {"ignore_no_variant": ignore_no_variant},
            )
            .await?,
            "_is_combination_possible_by_config",
        )?;
        if !possible {
            return Ok(Ret::Value(v!(false)));
        }
        // Python: `variant = self._get_variant_for_combination(combination)` (unit
        // product-mdl-product_template_2)
        let product = recs.model("product.product");
        let variant = ret_records(
            recs.call("_get_variant_for_combination", &[combination], &Object::new()).await?,
            &product,
            "product.template._get_variant_for_combination",
        )?;
        let dynamic =
            ret_bool(recs.call("has_dynamic_attributes", &[], &Object::new()).await?, "has_dynamic_attributes")?;
        if dynamic {
            // Python: `if variant and not variant.active: return False`
            // dynamic and the variant has been archived
            if !variant.is_empty() && !variant.get("active").await?.is_truthy() {
                return Ok(Ret::Value(v!(false)));
            }
        } else {
            // Python: `if not variant or not variant.active: return False`
            // not dynamic, the variant has been archived or deleted
            if variant.is_empty() || !variant.get("active").await?.is_truthy() {
                return Ok(Ret::Value(v!(false)));
            }
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_get_variant_for_combination(self, combination)`
    /// (product_template.py:1465): get the variant matching the combination.
    ///
    /// All of the values in combination must be present in the variant, and the
    /// variant should not have more attributes. Ignore the attributes that are
    /// not supposed to create variants.
    ///
    /// - param combination: recordset of `product.template.attribute.value`
    /// - returns: the variant if found, else empty
    pub(crate) async fn _get_variant_for_combination(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `filtered_combination = combination._without_no_variant_attributes()`
        let combination_recs = recs.browse(ids_of_value(&combination));
        let filtered_combination = ret_records(
            combination_recs.call("_without_no_variant_attributes", &[], &Object::new()).await?,
            &combination_recs,
            "_without_no_variant_attributes",
        )?;
        // Python: `return self.env['product.product'].browse(
        //          self._get_variant_id_for_combination(filtered_combination))` — the
        // id lookup is the `_get_variant_id_for_combination` of unit
        // product-mdl-product_template_2.
        let variant_id = ret_value(
            recs.call(
                "_get_variant_id_for_combination",
                &[rec_ids_value(&filtered_combination)?],
                &Object::new(),
            )
            .await?,
            "product.template._get_variant_id_for_combination",
        )?;
        Ok(Ret::Records(recs.model("product.product").browse(ids_of_value(&variant_id))))
    }
}
