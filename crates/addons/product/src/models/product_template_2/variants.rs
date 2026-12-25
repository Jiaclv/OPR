//! Port of `odoo/addons/product/models/product_template.py` lines 1481-1783
//! (unit product-mdl-product_template_2): the variant machinery of
//! `ProductTemplate` — creating the variant of a combination, the cached
//! variant id lookup, and the possible-combination enumerations
//! (`_cartesian_product`, `_get_possible_combinations` and their
//! "first"/"closest" entry points).
//!
//! The Python enumerations are generators; through the calling convention
//! they cross the dynamic calls as the materialized list of combinations
//! (each a `product.template.attribute.value` recordset travelling as ids —
//! see the Deviations in the status file). The internal helpers
//! (`cartesian_product`, `possible_combinations`,
//! `closest_possible_combinations`) keep the pruning logic of the Python
//! generators; only the laziness towards a consumer that stops early is not
//! reproduced.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::shared::{
    db_id, exclusion_pairs_from_value, exclusions_of, ids_of_value, rec_ids_value, ret_bool,
    ret_records, ret_value, ret_value_or_ids,
};

/// The `product.template.attribute.value` model of the combinations.
fn ptav_model(recs: &Records) -> Records {
    recs.model("product.template.attribute.value")
}

/// The body of `_cartesian_product` (product_template.py:1592): generate all
/// possible combinations for the attribute values (the cartesian product),
/// skipping invalid partial combinations before they are complete. Each line
/// of ``lines`` is one attribute line's candidate values; a line whose values
/// are all pruned or empty contributes the "no value chosen" branch.
pub(crate) async fn cartesian_product(recs: &Records, lines: Vec<Records>) -> OdooResult<Vec<Records>> {
    // Python: `if not product_template_attribute_values_per_line: return` — no
    // line at all generates no combination.
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    // Python: `lines = [ptav for ptav in per_line if len(ptav)]`
    let lines: Vec<Records> = lines.into_iter().filter(|line| !line.is_empty()).collect();
    // Python: `if not lines: yield self.env['product.template.attribute.value']; return`
    if lines.is_empty() {
        return Ok(vec![ptav_model(recs).browse(())]);
    }
    // Python: `all_exclusions = {browse(k): browse(v) for k, v in
    //          self._get_own_attribute_exclusions().items()}` — keyed by ptav id
    let exclusions_value = ret_value(
        recs.call("_get_own_attribute_exclusions", &[], &Object::new()).await?,
        "_get_own_attribute_exclusions",
    )?;
    let exclusions = exclusion_pairs_from_value(&exclusions_value)?;
    // Python: `current_exclusions = defaultdict(int)` — how many values of the
    // partial combination reject each value.
    let mut current_exclusions: HashMap<i64, i64> = HashMap::new();
    // Python: `partial_combination = self.env['product.template.attribute.value']`
    let mut partial_combination = ptav_model(recs).browse(());
    // Python: `value_index_per_line = [-1] * len(lines)` — -1 means no value
    // picked yet for the line in the current (partial) combination.
    let mut value_index_per_line: Vec<i64> = vec![-1; lines.len()];
    // Python: `line_index = 0` / `current_ptav = None`
    let mut line_index: usize = 0;
    let mut result: Vec<Records> = Vec::new();

    loop {
        let current_line_values = &lines[line_index];
        let mut current_ptav_index = value_index_per_line[line_index];
        let mut current_ptav: Option<Records> = None;

        if current_line_values.is_empty() {
            // For multi-checkbox attribute, the list is empty as we want to
            // start without any selected value
            if line_index == lines.len() - 1 {
                // submit combination if we're on the last line
                result.push(partial_combination.clone());
                // will break or continue further down as current_ptav_index is
                // always -1 here
            } else {
                line_index += 1;
                continue;
            }
        } else {
            // Python: `current_ptav = current_line_values[current_ptav_index]`
            // — the -1 index reads the last value in Python; it is re-read at
            // the value advance below before any use.
            current_ptav = Some(current_line_values.at(current_ptav_index)?);
        }

        // removing exclusions from current_ptav as we're removing it from
        // partial_combination
        if current_ptav_index >= 0 {
            let ptav = current_ptav.as_ref().expect("an index >= 0 has its value");
            let ptav_id = db_id(&ptav.id()?)?;
            for ptav_to_include_back in exclusions_of(&exclusions, ptav_id)? {
                *current_exclusions.entry(*ptav_to_include_back).or_insert(0) -= 1;
            }
            // Python: `partial_combination -= current_ptav`
            partial_combination = partial_combination.difference(ptav)?;
        }

        if current_ptav_index < current_line_values.len() as i64 - 1 {
            // go to next value of current line
            value_index_per_line[line_index] += 1;
            current_ptav_index = value_index_per_line[line_index];
            current_ptav = Some(lines[line_index].at(current_ptav_index)?);
        } else if line_index != 0 {
            // reset current line, and then go to previous line
            value_index_per_line[line_index] = -1;
            line_index -= 1;
            continue;
        } else {
            // we're done if we must reset first line
            break;
        }

        let ptav = current_ptav.as_ref().expect("the value was reloaded above");
        let ptav_id = db_id(&ptav.id()?)?;
        // adding exclusions from current_ptav as we're incorporating it in
        // partial_combination
        for ptav_to_exclude in exclusions_of(&exclusions, ptav_id)? {
            *current_exclusions.entry(*ptav_to_exclude).or_insert(0) += 1;
        }
        // Python: `partial_combination += current_ptav`
        partial_combination = partial_combination.concat_one(ptav)?;

        // test if included values excludes current value or if current value
        // exclude included values
        let rejected = current_exclusions.get(&ptav_id).copied().unwrap_or(0) != 0
            || exclusions_of(&exclusions, ptav_id)?
                .iter()
                .any(|excluded| partial_combination.ids().iter().any(|id| id.as_i64() == Some(*excluded)));
        if rejected {
            continue;
        }

        if line_index == lines.len() - 1 {
            // submit combination if we're on the last line
            result.push(partial_combination.clone());
        } else {
            // else we go to the next line
            line_index += 1;
        }
    }
    Ok(result)
}

/// The body of `_get_possible_combinations` (product_template.py:1694):
/// return the combinations that are possible, following the sequence of
/// attributes and values (see `_is_combination_possible` of the
/// `product_template.rs` unit for what is a possible combination).
pub(crate) async fn possible_combinations(
    tmpl: &Records,
    necessary_values: Option<&Value>,
) -> OdooResult<Vec<Records>> {
    tmpl.ensure_one()?;
    let ptavs = ptav_model(tmpl);
    // Python: `if not self.active: return "The product template is archived so
    // no combination is possible."` — a `return` in a generator: the
    // generator ends without yielding.
    if !tmpl.get("active").await?.is_truthy() {
        return Ok(Vec::new());
    }
    // Python: `necessary_values = necessary_values or self.env['product.template.attribute.value']`
    let necessary = match necessary_values.filter(|value| value.is_truthy()) {
        Some(value) => ptavs.browse(ids_of_value(value)),
        None => ptavs.browse(()),
    };
    // Python: `necessary_attribute_lines = necessary_values.mapped('attribute_line_id')`
    let necessary_attribute_lines = necessary.recs("attribute_line_id").await?;
    // Python: `attribute_lines = self.valid_product_template_attribute_line_ids.filtered(
    //          lambda ptal: ptal not in necessary_attribute_lines)`
    let valid_lines = tmpl.recs("valid_product_template_attribute_line_ids").await?;
    let necessary_lines_for_filter = necessary_attribute_lines.clone();
    let attribute_lines = valid_lines
        .filtered(move |ptal| {
            let necessary_lines = necessary_lines_for_filter.clone();
            Box::pin(async move { Ok(!necessary_lines.contains(ptal)?) })
        })
        .await?;

    let mut result: Vec<Records> = Vec::new();
    // Python: `if not attribute_lines and self._is_combination_possible(necessary_values):
    //          yield necessary_values`
    if attribute_lines.is_empty() {
        let possible = ret_bool(
            tmpl.call("_is_combination_possible", &[rec_ids_value(&necessary)?], &Object::new()).await?,
            "_is_combination_possible",
        )?;
        if possible {
            result.push(necessary.clone());
        }
    }

    // Python: `for ptal in attribute_lines: values_to_add =
    //          ptal.product_template_value_ids._only_active()` for non-multi
    // attributes, the empty recordset for the 'multi' display type.
    let mut per_line: Vec<Records> = Vec::new();
    for ptal in attribute_lines.iter() {
        let is_multi = ptal
            .recs("attribute_id")
            .await?
            .get("display_type")
            .await?
            .py_eq(&Value::from("multi"));
        if !is_multi {
            let values = ptal.recs("product_template_value_ids").await?;
            let only_active = ret_records(
                values.call("_only_active", &[], &Object::new()).await?,
                &values,
                "_only_active",
            )?;
            per_line.push(only_active);
        } else {
            per_line.push(ptavs.browse(()));
        }
    }

    // Python: `for partial_combination in self._cartesian_product(per_line):
    //          combination = partial_combination + necessary_values
    //          if self._is_combination_possible(combination): yield combination`
    for partial_combination in cartesian_product(tmpl, per_line).await? {
        let combination = partial_combination.concat_one(&necessary)?;
        let possible = ret_bool(
            tmpl.call("_is_combination_possible", &[rec_ids_value(&combination)?], &Object::new()).await?,
            "_is_combination_possible",
        )?;
        if possible {
            result.push(combination);
        }
    }
    // Python: `return "There are no remaining possible combination."` — the
    // trailing generator return carries no result for the consumers.
    Ok(result)
}

/// The body of `_get_closest_possible_combinations` (product_template.py:1752):
/// the possible combinations closest to ``combination`` — complete it if
/// incomplete, remove values from it if invalid before completing.
pub(crate) async fn closest_possible_combinations(
    tmpl: &Records,
    combination: &Value,
) -> OdooResult<Vec<Records>> {
    let mut combination = ptav_model(tmpl).browse(ids_of_value(combination));
    loop {
        // Python: `res = self._get_possible_combinations(necessary_values=combination)`
        let res = possible_combinations(tmpl, Some(&rec_ids_value(&combination)?)).await?;
        if !res.is_empty() {
            // If there is at least one result for the given combination we
            // consider that combination set, and we yield all the possible
            // combinations for it.
            return Ok(res);
        }
        // There are no results for the given combination, we try to
        // progressively remove values from it.
        // Python: `if not combination: return "There are no possible combination."`
        if combination.is_empty() {
            return Ok(Vec::new());
        }
        // Python: `combination = combination[:-1]`
        combination = combination.slice(0, Some(combination.len() - 1));
    }
}

method! {
    /// `_create_product_variant(self, combination, log_warning=False)`
    /// (product_template.py:1481): create if necessary and possible and
    /// return the product variant matching the given combination for this
    /// template.
    ///
    /// It is possible to create only if the template has dynamic attributes
    /// and the combination itself is possible. If we are in this case and the
    /// variant already exists but it is archived, it is activated instead of
    /// being created again.
    ///
    /// - param combination: the combination for which to get or create
    ///   variant. The combination must contain all necessary attributes,
    ///   including those of type no_variant.
    /// - param log_warning: whether a warning should be logged on fail
    /// - returns: the product variant matching the combination or none
    pub(crate) async fn _create_product_variant(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        let log_warning: bool = p.get("log_warning", false)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `Product = self.env['product.product']`
        let product = recs.model("product.product");
        // Python: `product_variant = self._get_variant_for_combination(combination)`
        let product_variant = ret_records(
            recs.call("_get_variant_for_combination", &[combination.clone()], &Object::new()).await?,
            &product,
            "product.template._get_variant_for_combination",
        )?;
        // Python: `if product_variant:`
        if !product_variant.is_empty() {
            // Python: `if not product_variant.active and self.has_dynamic_attributes()
            //          and self._is_combination_possible(combination):
            //          product_variant.active = True`
            let dynamic = ret_bool(
                recs.call("has_dynamic_attributes", &[], &Object::new()).await?,
                "has_dynamic_attributes",
            )?;
            let possible = ret_bool(
                recs.call("_is_combination_possible", &[combination.clone()], &Object::new()).await?,
                "_is_combination_possible",
            )?;
            if !product_variant.get("active").await?.is_truthy() && dynamic && possible {
                product_variant.set("active", true).await?;
            }
            return Ok(Ret::Records(product_variant));
        }

        // Python: `if not self.has_dynamic_attributes():`
        let dynamic = ret_bool(
            recs.call("has_dynamic_attributes", &[], &Object::new()).await?,
            "has_dynamic_attributes",
        )?;
        if !dynamic {
            if log_warning {
                // Python: `_logger.warning('The user #%s tried to create a variant
                // for the non-dynamic product %s.' % (self.env.user.id, self.id))`
                // (`_logger` = `logging.getLogger(__name__)`; the port keeps the
                // named logger of `odoo::logging`, the unit crate has no `log`
                // dependency — see the status file)
                odoo::logging::Logger::new("odoo.addons.product.models.product_template").warning(
                    format!(
                        "The user #{} tried to create a variant for the non-dynamic product {}.",
                        recs.env().uid(),
                        recs.get("id").await?.to_string(),
                    ),
                );
            }
            return Ok(Ret::Records(product.browse(())));
        }

        // Python: `if not self._is_combination_possible(combination):`
        let possible = ret_bool(
            recs.call("_is_combination_possible", &[combination.clone()], &Object::new()).await?,
            "_is_combination_possible",
        )?;
        if !possible {
            if log_warning {
                // Python: `_logger.warning('The user #%s tried to create an invalid
                // variant for the product %s.' % (self.env.user.id, self.id))`
                odoo::logging::Logger::new("odoo.addons.product.models.product_template").warning(
                    format!(
                        "The user #{} tried to create an invalid variant for the product {}.",
                        recs.env().uid(),
                        recs.get("id").await?.to_string(),
                    ),
                );
            }
            return Ok(Ret::Records(product.browse(())));
        }

        // Python: `return Product.sudo().create({
        //          'product_tmpl_id': self.id,
        //          'product_template_attribute_value_ids':
        //              [(6, 0, combination._without_no_variant_attributes().ids)]})`
        let combination_recs = ptav_model(recs).browse(ids_of_value(&combination));
        let without_no_variant = ret_records(
            combination_recs.call("_without_no_variant_attributes", &[], &Object::new()).await?,
            &combination_recs,
            "_without_no_variant_attributes",
        )?;
        let mut ptav_ids: Vec<Value> = Vec::with_capacity(without_no_variant.len());
        for id in without_no_variant.ids() {
            ptav_ids.push(Value::Int(db_id(id)?));
        }
        let created = product
            .sudo(true)
            .create(vec![vals! {
                "product_tmpl_id": db_id(&recs.id()?)?,
                "product_template_attribute_value_ids": v!([v!([6, 0, ptav_ids])]),
            }])
            .await?;
        Ok(Ret::Records(created))
    }
}

method! {
    /// `_create_first_product_variant(self, log_warning=False)`
    /// (product_template.py:1528): create if necessary and possible and
    /// return the first product variant for this template.
    ///
    /// - param log_warning: whether a warning should be logged on fail
    /// - returns: the first product variant or none
    pub(crate) async fn _create_first_product_variant(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let log_warning: bool = p.get("log_warning", false)?;
        p.done()?;
        // Python: `return self._create_product_variant(self._get_first_possible_combination(), log_warning)`
        let combination = ret_value_or_ids(
            recs.call("_get_first_possible_combination", &[], &Object::new()).await?,
            "_get_first_possible_combination",
        )?;
        Ok(recs
            .call(
                "_create_product_variant",
                &[combination],
                &vals! {"log_warning": log_warning},
            )
            .await?)
    }
}

method! {
    /// `_get_variant_id_for_combination(self, filtered_combination)`
    /// (product_template.py:1541), `@api.ormcache('self.id',
    /// 'frozenset(filtered_combination.ids)')`: see `_get_variant_for_combination`
    /// (the `product_template.rs` unit). This method returns an ID so it can
    /// be cached. Use sudo because the same result should be cached for all
    /// users.
    pub(crate) async fn _get_variant_id_for_combination(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let filtered_combination: Value = p.get("filtered_combination", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `combination_indices_ids = filtered_combination._ids2str()` — the
        // `','`-joined sorted ids (the `_ids2str` of `product.template.attribute.value`)
        let filtered = ptav_model(recs).browse(ids_of_value(&filtered_combination));
        let combination_indices_ids = ret_value(
            filtered.call("_ids2str", &[], &Object::new()).await?,
            "product.template.attribute.value._ids2str",
        )?
        .to_string();
        // Python: `domain = Domain('product_tmpl_id', '=', self.id)`
        let mut domain = Domain::condition(
            "product_tmpl_id",
            "=",
            CondValue::from_value(Value::Int(db_id(&recs.id()?)?)),
        );
        if !combination_indices_ids.is_empty() {
            // Python: `domain &= Domain('combination_indices', '=', combination_indices_ids)`
            domain = domain.and_(Domain::condition(
                "combination_indices",
                "=",
                CondValue::from_value(Value::from(combination_indices_ids.as_str())),
            ));
        } else {
            // Python: `domain &= Domain('combination_indices', 'in', ['', False])`
            domain = domain.and_(Domain::condition(
                "combination_indices",
                "in",
                CondValue::from_value(v!(["", false])),
            ));
        }
        // Python: `return self.env['product.product'].sudo().with_context(active_test=False)
        //          .search(domain, order='active DESC', limit=1).id`
        let found = recs
            .model("product.product")
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .search(&Value::from_vec(domain.iter_legacy()), 0, Some(1), Some("active DESC"))
            .await?;
        Ok(Ret::Value(super::shared::id_or_false(&found)?))
    }
}

method! {
    /// `_get_first_possible_variant_id(self)` (product_template.py:1559),
    /// `@api.ormcache('self.id')`: see `_create_first_product_variant`. This
    /// method returns an ID so it can be cached.
    pub(crate) async fn _get_first_possible_variant_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `return self._create_first_product_variant().id`
        let variant = ret_records(
            recs.call("_create_first_product_variant", &[], &Object::new()).await?,
            &recs.model("product.product"),
            "_create_first_product_variant",
        )?;
        Ok(Ret::Value(super::shared::id_or_false(&variant)?))
    }
}

method! {
    /// `_get_first_possible_combination(self, necessary_values=None)`
    /// (product_template.py:1565): see `_get_possible_combinations` (one
    /// iteration).
    ///
    /// This method return the same result (empty recordset) if no combination
    /// is possible at all which would be considered a negative result, or if
    /// there are no attribute lines on the template in which case the "empty
    /// combination" is actually a possible combination. Therefore the result
    /// of this method when empty should be tested with `_is_combination_possible`
    /// if it's important to know if the resulting empty combination is
    /// actually possible or not.
    pub(crate) async fn _get_first_possible_combination(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let necessary_values: Option<Value> = p.opt("necessary_values")?;
        p.done()?;
        // Python: `return next(self._get_possible_combinations(necessary_values),
        //          self.env['product.template.attribute.value'])`
        let combinations = ret_value(
            recs.call(
                "_get_possible_combinations",
                &[necessary_values.unwrap_or(null)],
                &Object::new(),
            )
            .await?,
            "_get_possible_combinations",
        )?;
        match combinations.as_slice().and_then(<[Value]>::first).cloned() {
            Some(ids) => Ok(Ret::Records(ptav_model(recs).browse(ids_of_value(&ids)))),
            None => Ok(Ret::Records(ptav_model(recs).browse(()))),
        }
    }
}

method! {
    /// `_get_first_available_combination(self, necessary_values=None)`
    /// (product_template.py:1578): return the first combination that is
    /// actually available to the customer.
    ///
    /// Unlike `_get_first_possible_combination`, this is the override point
    /// for modules that want to filter out combinations that are technically
    /// possible but not available (e.g. out of stock), falling back to the
    /// first possible one if none qualify.
    ///
    /// - param necessary_values: attribute values that must be part of the
    ///   returned combination.
    /// - returns: the first available combination, or an empty recordset if
    ///   there is none.
    pub(crate) async fn _get_first_available_combination(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let necessary_values: Option<Value> = p.opt("necessary_values")?;
        p.done()?;
        // Python: `return self._get_first_possible_combination(necessary_values)`
        Ok(recs
            .call(
                "_get_first_possible_combination",
                &[necessary_values.unwrap_or(null)],
                &Object::new(),
            )
            .await?)
    }
}

method! {
    /// `_cartesian_product(self, product_template_attribute_values_per_line)`
    /// (product_template.py:1592): generate all possible combinations for the
    /// attribute values (aka cartesian product). It is equivalent to
    /// itertools.product except it skips invalid partial combinations before
    /// they are complete.
    ///
    /// The Python method is a generator; through the calling convention the
    /// port receives the per-line values as arrays of ptav ids and returns
    /// the combinations as arrays of ids (see the status file).
    pub(crate) async fn _cartesian_product(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let per_line: Vec<Value> = p.get("product_template_attribute_values_per_line", Vec::new())?;
        p.done()?;
        let ptavs = ptav_model(recs);
        let lines = per_line.iter().map(|ids| ptavs.browse(ids_of_value(ids))).collect::<Vec<_>>();
        let combinations = cartesian_product(recs, lines).await?;
        let values = combinations
            .iter()
            .map(rec_ids_value)
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Value(Value::from_vec(values)))
    }
}

method! {
    /// `_get_possible_combinations(self, necessary_values=None)`
    /// (product_template.py:1694): generator returning combinations that are
    /// possible, following the sequence of attributes and values.
    ///
    /// See `_is_combination_possible` for what is a possible combination.
    /// When encountering an impossible combination, try to change the value
    /// of attributes by starting with the further regarding their sequences.
    /// Ignore attributes that have no values.
    ///
    /// - param necessary_values: values that must be in the returned combination
    /// - returns: the possible combinations
    ///
    /// The Python method is a generator; through the calling convention the
    /// port returns the combinations as an array of ptav id arrays (see the
    /// status file).
    pub(crate) async fn _get_possible_combinations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let necessary_values: Option<Value> = p.opt("necessary_values")?;
        p.done()?;
        let combinations = possible_combinations(recs, necessary_values.as_ref()).await?;
        let values = combinations
            .iter()
            .map(rec_ids_value)
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Value(Value::from_vec(values)))
    }
}

method! {
    /// `_get_closest_possible_combination(self, combination)`
    /// (product_template.py:1739): see `_get_closest_possible_combinations`
    /// (one iteration).
    ///
    /// This method return the same result (empty recordset) if no combination
    /// is possible at all which would be considered a negative result, or if
    /// there are no attribute lines on the template in which case the "empty
    /// combination" is actually a possible combination. Therefore the result
    /// of this method when empty should be tested with `_is_combination_possible`
    /// if it's important to know if the resulting empty combination is
    /// actually possible or not.
    pub(crate) async fn _get_closest_possible_combination(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        p.done()?;
        // Python: `return next(self._get_closest_possible_combinations(combination),
        //          self.env['product.template.attribute.value'])`
        let combinations = ret_value(
            recs.call("_get_closest_possible_combinations", &[combination], &Object::new()).await?,
            "_get_closest_possible_combinations",
        )?;
        match combinations.as_slice().and_then(<[Value]>::first).cloned() {
            Some(ids) => Ok(Ret::Records(ptav_model(recs).browse(ids_of_value(&ids)))),
            None => Ok(Ret::Records(ptav_model(recs).browse(()))),
        }
    }
}

method! {
    /// `_get_closest_possible_combinations(self, combination)`
    /// (product_template.py:1752): generator returning the possible
    /// combinations that are the closest to the given combination.
    ///
    /// If the given combination is incomplete, try to complete it. If the
    /// given combination is invalid, try to remove values from it before
    /// completing it.
    ///
    /// - param combination: the values to include if they are possible
    /// - returns: the possible combinations that are including as much
    ///   elements as possible from the given combination.
    ///
    /// The Python method is a generator; through the calling convention the
    /// port returns the combinations as an array of ptav id arrays (see the
    /// status file).
    pub(crate) async fn _get_closest_possible_combinations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let combination: Value = p.get("combination", Value::Null)?;
        p.done()?;
        let combinations = closest_possible_combinations(recs, &combination).await?;
        let values = combinations
            .iter()
            .map(rec_ids_value)
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Value(Value::from_vec(values)))
    }
}
