//! The optimization machinery of `odoo/orm/domains.py` (unit: orm-domain):
//! the registration tables of the condition and nary optimizations (Python
//! builds them with the `operator_optimization`, `field_type_optimization`,
//! `nary_optimization` and `nary_condition_optimization` decorators), the
//! nary sort key, and the optimizations themselves.
//!
//! The optimizations go through the search/access/crud units where Python
//! calls the ORM: `Records::_search` / `_as_query` / `search`
//! (models_search), `check_field_access` / `_access_domain` / `has_access`
//! (models_access), `get_property_definition` (models_schema).

use std::sync::Arc;

use indexmap::IndexMap;
use once_cell::sync::Lazy;

use odoo::prelude::*;

use super::condition::{
    field_bypass_search_access, field_context, field_falsy_is_none, field_has_sql, field_is_relational,
};
use super::domain::{condition_from, is_same_object, Domain, DomainCondition, DomainCustom, NaryDomain, NaryKind};
use super::operators::{NEGATIVE_CONDITION_OPERATORS, _INVERSE_OPERATOR, OptimizationLevel};
use super::value::{intersection, union, CondValue, OrderedSet};
use super::temporal::{
    _optimize_type_date, _optimize_type_date_relative, _optimize_type_datetime, _optimize_type_datetime_relative,
};
use crate::fields::{BoxedFieldFuture, FieldArgs, FieldType, SelectionSpec};
use crate::identifiers::Id;
use crate::query::{Query, TableSQL};
use crate::records::Records;

/// `(condition, model) -> Domain`: one registered condition optimization
/// (`ConditionOptimization`).
pub(crate) type ConditionOptimization =
    for<'a> fn(&'a DomainCondition, &'a Records) -> BoxedFieldFuture<'a, Domain>;

/// `(nary kind, children, model) -> children`: one registered merge of nary
/// children (`MergeOptimization`).
pub(crate) type MergeOptimization = Arc<
    dyn for<'a> Fn(NaryKind, &'a [Domain], &'a Records) -> BoxedFieldFuture<'a, Vec<Domain>> + Send + Sync,
>;

/// `_OPTIMIZATIONS_FOR`: the condition optimizations per level, indexed by
/// operator or field type.
static OPTIMIZATIONS_FOR: Lazy<IndexMap<OptimizationLevel, IndexMap<&'static str, Vec<ConditionOptimization>>>> =
    Lazy::new(|| {
        let mut mappings: IndexMap<OptimizationLevel, IndexMap<&'static str, Vec<ConditionOptimization>>> =
            IndexMap::new();
        for level in [OptimizationLevel::Basic, OptimizationLevel::DynamicValues, OptimizationLevel::Full] {
            mappings.insert(level, IndexMap::new());
        }
        fn register(
            mappings: &mut IndexMap<OptimizationLevel, IndexMap<&'static str, Vec<ConditionOptimization>>>,
            level: OptimizationLevel,
            keys: &[&'static str],
            optimization: ConditionOptimization,
        ) {
            for key in keys {
                mappings[&level].entry(key).or_default().push(optimization);
            }
        }

        // --- operator optimizations
        register(&mut mappings, OptimizationLevel::Basic, &["=?"], _operator_equal_if_value);
        register(&mut mappings, OptimizationLevel::Basic, &["=", "!="], _operator_equal_as_in);
        register(&mut mappings, OptimizationLevel::Basic, &["in", "not in"], _optimize_in_set);
        register(&mut mappings, OptimizationLevel::Basic, &["in", "not in"], _optimize_in_required);
        register(
            &mut mappings,
            OptimizationLevel::Basic,
            &["any", "not any", "any!", "not any!"],
            _optimize_any_domain,
        );
        // `[_optimize_any_domain_at_level(level) for level if level > NONE]`
        register(
            &mut mappings,
            OptimizationLevel::Basic,
            &["any", "not any", "any!", "not any!"],
            _optimize_any_domain_at_basic,
        );
        register(
            &mut mappings,
            OptimizationLevel::DynamicValues,
            &["any", "not any", "any!", "not any!"],
            _optimize_any_domain_at_dynamic,
        );
        register(
            &mut mappings,
            OptimizationLevel::Full,
            &["any", "not any", "any!", "not any!"],
            _optimize_any_domain_at_full,
        );
        register(
            &mut mappings,
            OptimizationLevel::Basic,
            &["like", "not like", "ilike", "not ilike", "=like", "not =like", "=ilike", "not =ilike"],
            _optimize_like_str,
        );
        register(&mut mappings, OptimizationLevel::Full, &["parent_of", "child_of"], _operator_hierarchy);
        register(&mut mappings, OptimizationLevel::DynamicValues, &["access"], _operator_access_rule_domain);
        register(&mut mappings, OptimizationLevel::Full, &["any", "not any"], _optimize_any_with_rights);

        // --- field type optimizations
        register(
            &mut mappings,
            OptimizationLevel::Basic,
            &["many2one", "one2many", "many2many"],
            _optimize_relational_name_search,
        );
        register(&mut mappings, OptimizationLevel::Basic, &["boolean"], _optimize_boolean_in);
        register(&mut mappings, OptimizationLevel::Full, &["boolean"], _optimize_boolean_in_all);
        register(&mut mappings, OptimizationLevel::Basic, &["date"], _optimize_type_date);
        register(&mut mappings, OptimizationLevel::DynamicValues, &["date"], _optimize_type_date_relative);
        register(&mut mappings, OptimizationLevel::Basic, &["datetime"], _optimize_type_datetime);
        register(
            &mut mappings,
            OptimizationLevel::DynamicValues,
            &["datetime"],
            _optimize_type_datetime_relative,
        );
        register(
            &mut mappings,
            OptimizationLevel::DynamicValues,
            &["properties"],
            _optimize_properties_date_datetime,
        );
        register(&mut mappings, OptimizationLevel::DynamicValues, &["selection"], _optimize_type_selection);
        register(&mut mappings, OptimizationLevel::Full, &["many2one"], _optimize_m2o_bypass_comodel_id_lookup);
        register(&mut mappings, OptimizationLevel::Full, &["one2many", "many2many"], _optimize_x2m_in_operator);

        mappings
    });

/// `_MERGE_OPTIMIZATIONS`: the registered merges of nary children, in
/// registration order.
static MERGE_OPTIMIZATIONS: Lazy<Vec<MergeOptimization>> = Lazy::new(|| {
    vec![
        nary_condition_optimization(&["in", "not in"], None, _merge_set_conditions_mono_value),
        nary_condition_optimization(&["in"], Some(&["many2many", "one2many"]), _merge_set_conditions_x2many_in),
        nary_condition_optimization(&["not in"], Some(&["many2many", "one2many"]), _merge_set_conditions_x2many_not_in),
        nary_condition_optimization(&["any"], Some(&["many2one", "one2many", "many2many"]), _merge_any),
        nary_condition_optimization(&["any!"], Some(&["many2one", "one2many", "many2many"]), _merge_any),
        nary_condition_optimization(&["not any"], Some(&["many2one", "one2many", "many2many"]), _merge_not_any),
        nary_condition_optimization(&["not any!"], Some(&["many2one", "one2many", "many2many"]), _merge_not_any),
        Arc::new(_optimize_same_conditions),
    ]
});

/// The registered merges (`_MERGE_OPTIMIZATIONS`), for
/// `NaryDomain::optimize_step`.
pub(super) fn merge_optimizations() -> &'static [MergeOptimization] {
    &MERGE_OPTIMIZATIONS
}

/// The optimizations registered for one level and one key (an operator or a
/// field type — `_OPTIMIZATIONS_FOR[level][key]`).
pub(super) fn registered_optimizations(level: OptimizationLevel, key: &str) -> &'static [ConditionOptimization] {
    static EMPTY: Lazy<Vec<ConditionOptimization>> = Lazy::new(Vec::new);
    OPTIMIZATIONS_FOR
        .get(&level)
        .and_then(|mapping| mapping.get(key))
        .map(|v| v.as_slice())
        .unwrap_or(&EMPTY)
}

/// `condition._field(model).type` — the Python type name of the field
/// (`'boolean'`, `'many2one'`, ...).
pub(crate) fn condition_field_type(condition: &DomainCondition, model: &Records) -> OdooResult<&'static str> {
    Ok(condition.field(model)?.ty.python_name())
}

/// `condition._field(model).name`.
pub(crate) fn condition_field_name(condition: &DomainCondition, model: &Records) -> OdooResult<String> {
    Ok(condition.field(model)?.name.clone())
}

/// The condition of a domain, when the domain is one.
fn domain_condition(domain: &Domain) -> Option<&DomainCondition> {
    domain.as_condition()
}

// --------------------------------------------------
// Optimizations: registration helpers
// --------------------------------------------------

/// `nary_condition_optimization(operators, field_types)`: build a merge
/// optimization that groups the adjacent condition children sharing the same
/// field expression among ``operators``, and runs ``optimization`` on each
/// group (when it has more than one condition and, when ``field_types`` is
/// given, when the field is of one of those types).
fn nary_condition_optimization(
    operators: &'static [&'static str],
    field_types: Option<&'static [&'static str]>,
    optimization: fn(NaryKind, Vec<DomainCondition>, &Records) -> BoxedFieldFuture<'_, Vec<Domain>>,
) -> MergeOptimization {
    Arc::new(move |cls: NaryKind, domains: &[Domain], model: &Records| {
        Box::pin(async move {
            // trick: result remains None until an optimization is applied,
            // after which it becomes the optimization of domains[:index]
            let mut result: Option<Vec<Domain>> = None;
            // when not None, domains[block:index] are all conditions with the
            // same field_expr
            let mut block: Option<usize> = None;

            let mut index = 0usize;
            loop {
                // enumerating domains and adding the sentinel as the stop
                // item, so that the last loop merges the domains and stops
                // the iteration
                let (index_here, domain) =
                    if index < domains.len() { (index, Some(&domains[index])) } else { (domains.len(), None) };
                let matching = match domain.and_then(domain_condition) {
                    Some(condition) => operators.contains(&condition.operator.as_str()),
                    None => false,
                };

                if let Some(block_index) = block {
                    let same_field = match domain.and_then(domain_condition) {
                        Some(condition) => {
                            condition.field_expr == domain_condition(&domains[block_index])
                                .expect("block holds a condition")
                                .field_expr
                        }
                        None => false,
                    };
                    // Python: `not (matching and domain.field_expr == domains[block].field_expr)`
                    // — a condition with another operator ends the block even
                    // on the same field
                    if !(matching && same_field) {
                        // optimize domains[block:index] if necessary and
                        // "flush" them in result
                        let type_ok = if block_index < index_here.saturating_sub(1) {
                            match field_types {
                                None => true,
                                Some(types) => types.contains(&condition_field_type(
                                    domain_condition(&domains[block_index]).expect("block holds a condition"),
                                    model,
                                )?),
                            }
                        } else {
                            false
                        };
                        if type_ok {
                            if result.is_none() {
                                result = Some(domains[..block_index].to_vec());
                            }
                            let group: Vec<DomainCondition> = domains[block_index..index_here]
                                .iter()
                                .map(|d| d.as_condition().expect("block holds conditions").clone())
                                .collect();
                            result
                                .as_mut()
                                .expect("set above")
                                .extend(optimization(cls, group, model).await?);
                        } else if result.is_some() {
                            result
                                .as_mut()
                                .expect("set above")
                                .extend(domains[block_index..index_here].iter().cloned());
                        }
                        block = None;
                    }
                }

                // block is None or (matching and domain.field_expr == domains[block].field_expr)
                let Some(domain) = domain else { break };
                if matching {
                    if block.is_none() {
                        block = Some(index_here);
                    }
                } else if result.is_some() {
                    result.as_mut().expect("set above").push(domain.clone());
                }
                index = index_here + 1;
            }

            // block is None
            Ok(result.unwrap_or_else(|| domains.to_vec()))
        })
    })
}

// --------------------------------------------------
// Optimizations: conditions
// --------------------------------------------------

/// `a =? b  <=>  not b or a = b` (`_operator_equal_if_value`).
fn _operator_equal_if_value<'a>(
    condition: &'a DomainCondition,
    _model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        if !condition.value.is_truthy() {
            return Ok(Domain::true_());
        }
        Ok(condition_from(condition.field_expr.clone(), "=", condition.value.clone()))
    })
}

/// Equality operators (`_operator_equal_as_in`): validation for some types
/// and translate collection into 'in'.
fn _operator_equal_as_in<'a>(
    condition: &'a DomainCondition,
    _model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let value = &condition.value;
        let operator = if condition.operator == "=" { "in" } else { "not in" };
        let new_value = if value.is_collection() {
            let items = value.as_value_list();
            if items.is_empty() {
                // views sometimes use ('user_ids', '!=', []) to indicate the
                // user is set
                log::warn!("The domain condition {condition:?} should compare with False.");
                OrderedSet::new([Value::Bool(false)])
            } else {
                log::warn!("The domain condition {condition:?} should use the 'in' or 'not in' operator.");
                OrderedSet::new(items)
            }
        } else if let CondValue::Sql(sql) = value {
            // transform '=' SQL("x") into 'in' SQL("(x)")
            return Ok(condition_from(
                condition.field_expr.clone(),
                operator,
                CondValue::Sql(super::value::paren_sql(sql.clone())?),
            ));
        } else {
            let single = match value {
                CondValue::Value(v) => v.clone(),
                other => return Err(OdooError::internal(format!("unexpected condition value {other:?}"))),
            };
            OrderedSet::new([single])
        };
        Ok(condition_from(condition.field_expr.clone(), operator, CondValue::Set(new_value)))
    })
}

/// Make sure the value is an ordered set or use 'any' operator
/// (`_optimize_in_set`).
fn _optimize_in_set<'a>(condition: &'a DomainCondition, _model: &'a Records) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let value = &condition.value;
        if let CondValue::Set(set) = value {
            if !set.is_empty() {
                // very common case, just skip creation of a new Domain instance
                return Ok(Domain::Condition(condition.clone()));
            }
        }
        if value.is_any_type() {
            let operator = if condition.operator == "in" { "any" } else { "not any" };
            return Ok(condition_from(condition.field_expr.clone(), operator, value.clone()));
        }
        if !value.is_truthy() {
            return Ok(if condition.operator == "in" { Domain::false_() } else { Domain::true_() });
        }
        let new_value = if !value.is_collection() {
            // TODO show warning, note that condition.field_expr in
            // ('group_ids', 'user_ids') gives a lot of them
            log::debug!("The domain condition {condition:?} should have a list value.");
            OrderedSet::new(value.as_value_list())
        } else {
            OrderedSet::new(value.as_value_list())
        };
        Ok(condition_from(condition.field_expr.clone(), condition.operator.clone(), CondValue::Set(new_value)))
    })
}

/// Remove checks against a null value for required fields
/// (`_optimize_in_required`).
fn _optimize_in_required<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let value = condition.value.clone();
        let field = condition.field(model)?;
        // Python: field.falsy_value is None and ((field.required and field in
        // model.env.registry.not_null_fields) or field.name == 'id') and
        // all(model._ids) — only optimize if there are no NewIds
        let has_not_null = model
            .env()
            .registry()
            .not_null_fields
            .contains(&(model.model_name().to_string(), field.name.clone()));
        if field_falsy_is_none(field)
            && ((field.required == Some(true) && has_not_null) || field.name == "id")
            && model.ids().iter().all(|id| id.is_truthy())
        {
            let items = value.as_value_list();
            let kept: Vec<Value> =
                items.into_iter().filter(|v| !matches!(v, Value::Bool(false))).collect();
            let new_value = CondValue::Set(OrderedSet::new(kept));
            if set_len(&new_value) == set_len(&value) {
                return Ok(Domain::Condition(condition.clone()));
            }
            return Ok(condition_from(condition.field_expr.clone(), condition.operator.clone(), new_value));
        }
        Ok(Domain::Condition(condition.clone()))
    })
}

fn set_len(value: &CondValue) -> usize {
    match value {
        CondValue::Set(set) => set.len(),
        CondValue::Value(_) => value.as_value_list().len(),
        _ => 0,
    }
}

/// Make sure the value is an optimized domain (or Query or SQL)
/// (`_optimize_any_domain`).
fn _optimize_any_domain<'a>(condition: &'a DomainCondition, model: &'a Records) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let value = &condition.value;
        if value.is_any_type() && !matches!(value, CondValue::Domain(_)) {
            if matches!(condition.operator.as_str(), "any" | "not any") {
                // update operator to 'any!'
                return Ok(condition_from(
                    condition.field_expr.clone(),
                    format!("{}!", condition.operator),
                    value.clone(),
                ));
            }
            return Ok(Domain::Condition(condition.clone()));
        }
        let raw = match value {
            CondValue::Value(raw) => raw.clone(),
            // the value already is a domain: `Domain(value)` is the value itself
            _ => return Ok(Domain::Condition(condition.clone())),
        };
        let domain = Domain::new(&raw)?;
        if condition_field_name(condition, model)? == "id" {
            // id ANY domain  <=>  domain
            // id NOT ANY domain  <=>  ~domain
            return Ok(if matches!(condition.operator.as_str(), "any" | "any!") {
                domain
            } else {
                domain.not()
            });
        }
        if let CondValue::Domain(parsed) = value {
            if **parsed == domain {
                // avoid recreating the same condition
                return Ok(Domain::Condition(condition.clone()));
            }
        }
        Ok(condition_from(
            condition.field_expr.clone(),
            condition.operator.clone(),
            CondValue::Domain(Box::new(domain)),
        ))
    })
}

/// `_optimize_any_domain_at_level`: optimize the sub-domain with the comodel
/// at the given level.
fn _optimize_any_domain_at_level<'a>(
    level: OptimizationLevel,
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let domain = match &condition.value {
            CondValue::Domain(domain) => (**domain).clone(),
            _ => return Ok(Domain::Condition(condition.clone())),
        };
        let field = condition.field(model)?;
        if !field.ty.is_relational() {
            return Err(condition._raise("Cannot use 'any' with non-relational fields"));
        }
        let comodel_name = field
            .comodel()
            .ok_or_else(|| condition._raise("Cannot determine the comodel relation"))?;
        let mut comodel = match model.env().try_model(comodel_name) {
            Ok(comodel) => comodel,
            // Python: `except KeyError: condition._raise("Cannot determine
            // the comodel relation")`
            Err(_) => return Err(condition._raise("Cannot determine the comodel relation")),
        };

        match field.ty {
            FieldType::Many2many | FieldType::One2many => {
                comodel = comodel.with_context(field_context(field));
            }
            _ => {
                comodel = comodel.with_context(vals! {"active_test": false});
            }
        }

        if let Some(context_value) = model.env().context().get("search_domain").cloned() {
            if let Ok(search_domain) = Domain::new(&context_value) {
                // model with search_domain like (field, 'any', comodel_domain)
                // => comodel with comodel_domain; a plain (field, 'in', ids)
                // condition on the same field is just as informative: it
                // directly constrains the comodel's own 'id'. '=' is not
                // checked: it's always normalized to 'in' by the time a
                // domain is fully optimized (see _operator_equal_as_in), so
                // it can never survive here.
                let terms: Vec<Domain> = search_domain
                    .iter_conditions()
                    .iter()
                    .filter(|c| {
                        c.is_condition(&condition.field_expr, &[], None)
                            && (matches!(c.value, CondValue::Domain(_)) || c.operator == "in")
                    })
                    .map(|c| match &c.value {
                        CondValue::Domain(d) => (**d).clone(),
                        _ => condition_from("id", c.operator.clone(), c.value.clone()),
                    })
                    .collect();
                let mut comodel_domain = Domain::or_all(terms);
                if comodel_domain.is_false() && !search_domain.is_false() {
                    // we don't know the constraining condition
                    if field.ty == FieldType::Many2one
                        && (field.store == Some(true) || field_has_sql(field))
                        && level > OptimizationLevel::Basic
                    {
                        // restrict using the whole domain:
                        //   def restricted_domain_sql(table):
                        //       sub_query = model.sudo()._search(search_domain,
                        //                                        active_test=False,
                        //                                        bypass_access=True)
                        //       return SQL("%s IN %s", table.id,
                        //                  sub_query.subselect(sub_query.table[field.name]))
                        let model = model.clone();
                        let search_domain = search_domain.clone();
                        let field_name = field.name.clone();
                        comodel_domain = Domain::custom(
                            Some(Arc::new(move |table: &TableSQL| {
                                let model = model.clone();
                                let search_domain = search_domain.clone();
                                let field_name = field_name.clone();
                                let table = table.clone();
                                Box::pin(async move {
                                    let sub_query =
                                        model.sudo(true)._search(&search_domain, 0, None, None, false, true).await?;
                                    let sub_select = sub_query
                                        .subselect(&[sub_query.table().get_field_sql(&field_name).await?])?;
                                    odoo_tools::sql::SQL::format(
                                        "%s IN %s",
                                        [
                                            odoo_tools::sql::SqlArg::Sql(table.id()?),
                                            odoo_tools::sql::SqlArg::Sql(sub_select),
                                        ],
                                    )
                                }) as BoxedFieldFuture<'static, odoo_tools::sql::SQL>
                            })),
                            None,
                            None,
                        )?;
                    } else {
                        // in general case, accept all
                        comodel_domain = Domain::true_();
                    }
                }
                comodel = comodel
                    .with_context(vals! {"search_domain": Value::from_vec(comodel_domain.iter_legacy())});
            }
        }

        let domain = domain._optimize(&comodel, level).await?;
        // const if the domain is empty, the result is a constant
        // if the domain is True, we keep it as is
        if domain.is_false() {
            return Ok(if matches!(condition.operator.as_str(), "any" | "any!") {
                Domain::false_()
            } else {
                Domain::true_()
            });
        }
        // Python: `if domain is value: return self` — the sub-domain is
        // mutated in place there; here a structurally equal sub-domain that
        // was leveled up is a new object, and the condition is rebuilt
        // around it
        if condition.domain_value().is_some_and(|value| is_same_object(value, &domain)) {
            // avoid recreating the same condition
            return Ok(Domain::Condition(condition.clone()));
        }
        Ok(condition_from(
            condition.field_expr.clone(),
            condition.operator.clone(),
            CondValue::Domain(Box::new(domain)),
        ))
    })
}

fn _optimize_any_domain_at_basic<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    _optimize_any_domain_at_level(OptimizationLevel::Basic, condition, model)
}

fn _optimize_any_domain_at_dynamic<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    _optimize_any_domain_at_level(OptimizationLevel::DynamicValues, condition, model)
}

fn _optimize_any_domain_at_full<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    _optimize_any_domain_at_level(OptimizationLevel::Full, condition, model)
}

/// Validate value for pattern matching, must be a str (`_optimize_like_str`).
fn _optimize_like_str<'a>(condition: &'a DomainCondition, model: &'a Records) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let value = &condition.value;
        if !value.is_truthy() {
            // =like matches only empty string (inverse the condition)
            // Python reads the field first: relational and non-relation
            // fields behave differently
            let field = condition.field(model)?;
            let is_relational = field_is_relational(field);
            let result = NEGATIVE_CONDITION_OPERATORS.contains_key(condition.operator.as_str())
                == condition.operator.contains('=');
            if is_relational || condition.operator.contains('=') {
                let operator = if result { "!=" } else { "=" };
                return Ok(condition_from(
                    condition.field_expr.clone(),
                    operator,
                    CondValue::from_value(Value::Bool(false)),
                ));
            }
            return Ok(Domain::Bool(result));
        }
        if matches!(value.as_value(), Some(Value::Str(_))) {
            return Ok(Domain::Condition(condition.clone()));
        }
        if matches!(value, CondValue::Sql(_)) {
            return Err(condition._raise_type("Use Domain.custom instead of SQL"));
        }
        if condition.operator.contains('=') {
            return Err(condition._raise_type("The pattern to match must be a string"));
        }
        let as_str = match value.as_value() {
            Some(v) => Value::from(v.to_string()),
            None => return Err(condition._raise_type("The pattern to match must be a string")),
        };
        Ok(condition_from(condition.field_expr.clone(), condition.operator.clone(), CondValue::Value(as_str)))
    })
}

/// Search relational using `display_name` (`_optimize_relational_name_search`):
/// when a relational field is compared to a string, we actually want to make
/// a condition on the `display_name` field. Negative conditions are
/// translated into a "not any" for consistency.
fn _optimize_relational_name_search<'a>(
    condition: &'a DomainCondition,
    _model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let operator = condition.operator.clone();
        let value = condition.value.clone();
        let positive_operator =
            NEGATIVE_CONDITION_OPERATORS.get(operator.as_str()).copied().unwrap_or(operator.as_str()).to_string();
        let any_operator = if positive_operator == operator { "any" } else { "not any" };
        // Handle like operator
        if operator.ends_with("like") {
            return Ok(condition_from(
                condition.field_expr.clone(),
                any_operator,
                CondValue::Domain(Box::new(condition_from("display_name", positive_operator, value))),
            ));
        }
        // Handle inequality as not supported
        if (operator.starts_with('<') || operator.starts_with('>')) && matches!(value.as_value(), Some(Value::Str(_))) {
            return Err(condition._raise_type("Inequality not supported for relational field using a string"));
        }
        // Handle equality with str values
        if positive_operator != "in" || !value.is_collection() {
            return Ok(Domain::Condition(condition.clone()));
        }
        let items = value.as_value_list();
        let (str_values, other_values): (Vec<Value>, Vec<Value>) =
            items.into_iter().partition(|v| matches!(v, Value::Str(_)));
        if str_values.is_empty() {
            return Ok(Domain::Condition(condition.clone()));
        }
        let mut domain = condition_from(
            condition.field_expr.clone(),
            any_operator,
            CondValue::Domain(Box::new(condition_from(
                "display_name",
                operator.clone(),
                CondValue::Set(OrderedSet::new(str_values)),
            ))),
        );
        if !other_values.is_empty() {
            let other = condition_from(
                condition.field_expr.clone(),
                operator,
                CondValue::Set(OrderedSet::new(other_values)),
            );
            if positive_operator == condition.operator {
                domain = domain.or_(other);
            } else {
                domain = domain.and_(other);
            }
        }
        Ok(domain)
    })
}

/// `b in boolean_values` (`_optimize_boolean_in`).
fn _optimize_boolean_in<'a>(condition: &'a DomainCondition, _model: &'a Records) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let value = &condition.value;
        let operator = condition.operator.as_str();
        if !matches!(operator, "in" | "not in") || !value.is_collection() {
            return Err(condition._raise(&format!(
                "Cannot compare {} to a value which is not a collection of length 1",
                condition.field_expr
            )));
        }
        let items = value.as_value_list();
        let all_bools = items.iter().all(|v| matches!(v, Value::Bool(_)));
        let (new_operator, new_value) = if all_bools {
            (operator.to_string(), value.clone())
        } else {
            // parse the values
            log::warn!("Since 20.0, compare booleans only with booleans in {condition:?}");
            let mut parsed = OrderedSet::default();
            for v in items {
                let as_bool = match v {
                    Value::Str(s) => odoo_tools::misc::str2bool(&Value::from(s.to_lowercase()), Some(false))?,
                    other => other.to_bool(),
                };
                parsed.add(Value::Bool(as_bool));
            }
            (operator.to_string(), CondValue::Set(parsed))
        };
        let items = new_value.as_value_list();
        if items.len() == 1 && !items.iter().any(|v| v.is_truthy()) {
            // when comparing boolean values, always compare to [True] if
            // possible; it eases the implementation of search methods
            let new_operator = _INVERSE_OPERATOR[new_operator.as_str()];
            return Ok(condition_from(
                condition.field_expr.clone(),
                new_operator,
                CondValue::Set(OrderedSet::new([Value::Bool(true)])),
            ));
        }
        Ok(condition_from(condition.field_expr.clone(), new_operator, new_value))
    })
}

/// `b in [True, False]  =>  True` (`_optimize_boolean_in_all`).
pub(in crate::domains) fn _optimize_boolean_in_all<'a>(
    condition: &'a DomainCondition,
    _model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        if condition.value.is_collection() {
            let items = condition.value.as_value_list();
            let only_bools = items.iter().all(|v| matches!(v, Value::Bool(_)));
            let has_false = items.iter().any(|v| !v.is_truthy());
            let has_true = items.iter().any(|v| v.is_truthy());
            // set(condition.value) == {False, True}: the tautology is
            // simplified to a boolean; note that this optimization removes
            // fields (like active) from the domain, so we do this only on
            // FULL level to avoid removing it from sub-domains
            if only_bools && has_false && has_true {
                return Ok(Domain::Bool(condition.operator == "in"));
            }
        }
        Ok(Domain::Condition(condition.clone()))
    })
}

/// Transform expressions like `(field, 'not in', excl)` into
/// `(field, 'in', incl)` (`_optimize_type_selection`). This may lead to
/// better performance if `field` is indexed.
fn _optimize_type_selection<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let field = condition.field(model)?;
        let selection = match &field.args {
            FieldArgs::Selection { selection, .. } => selection.as_ref(),
            _ => None,
        };
        // Python: field._selection — the resolved list; a method selection has
        // no list to intersect with, the condition stays as it is
        let pairs = match selection {
            Some(SelectionSpec::Static(pairs)) => pairs,
            _ => return Ok(Domain::Condition(condition.clone())),
        };
        // Python: `not any(condition.value)` — the condition stays when none
        // of the excluded values is truthy (e.g. `not in [False]` should
        // remain like that)
        let any_truthy = condition.value.as_value_list().iter().any(|v| v.is_truthy());
        if condition.operator != "not in"
            || condition.field_expr.contains('.')
            || !any_truthy
        {
            return Ok(Domain::Condition(condition.clone()));
        }
        let excluded = match &condition.value {
            CondValue::Set(set) => set.clone(),
            other => OrderedSet::new(other.as_value_list()),
        };
        let mut included = OrderedSet::new(pairs.iter().map(|(value, _label)| Value::from(value.as_str())));
        included.add(Value::Bool(false));
        included = included.difference(&excluded);
        Ok(condition_from(condition.field_expr.clone(), "in", CondValue::Set(included)))
    })
}

/// Transform a hierarchy operator into a simpler domain
/// (`_operator_hierarchy`). The comodel resolution and the parent/child walk
/// need the search machinery of unit orm-search.
fn _operator_hierarchy<'a>(condition: &'a DomainCondition, model: &'a Records) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        // Python: `if value is False: return FALSE`
        if matches!(condition.value.as_value(), Some(Value::Bool(false))) {
            return Ok(Domain::false_());
        }
        let field = condition.field(model)?;
        let not_relational = || {
            condition._raise(&format!(
                "Cannot execute {} for {}, works only for relational fields",
                condition.operator,
                field.display_name()
            ))
        };
        let comodel: Records;
        let mut field_name = field.name.clone();
        match field.ty {
            FieldType::Many2one => {
                let comodel_name =
                    field.comodel().ok_or_else(not_relational)?.to_string();
                comodel = model.env().model(&comodel_name).with_context(vals! {"active_test": false});
            }
            FieldType::One2many | FieldType::Many2many => {
                let comodel_name =
                    field.comodel().ok_or_else(not_relational)?.to_string();
                comodel = model.env().model(&comodel_name).with_context(field_context(field));
            }
            _ if field.name == "id" => {
                comodel = model.clone();
            }
            _ => return Err(not_relational()),
        }
        let comodel_sudo = comodel.sudo(true).with_context(vals! {"active_test": false});
        let mut parent = comodel.class().parent_name().to_string();
        if comodel.model_name() == model.model_name() {
            if condition.field_expr != "id" {
                parent = condition.field_expr.clone();
            }
            if field.ty == FieldType::Many2one {
                // the resulting domain is on 'id'
                field_name = "id".to_string();
            }
        }
        // Python then collects the initial ids and strings
        // (`coids, other_values = partition(lambda v: isinstance(v, int), value)`)
        let raw_values: Vec<Value> = match &condition.value {
            CondValue::Value(value) => vec![value.clone()],
            other => other.as_value_list(),
        };
        let (int_values, other_values): (Vec<Value>, Vec<Value>) =
            odoo_tools::misc::partition(|value| value.as_i64().is_some(), raw_values);
        let mut coids: Vec<i64> = int_values.iter().filter_map(Value::as_i64).collect();
        let mut search_domain = Domain::false_();
        if field.ty == FieldType::Many2many {
            // always search for many2many
            search_domain = search_domain.or_(Domain::condition(
                "id",
                "in",
                CondValue::Set(OrderedSet::new(int_values)),
            ));
            coids = Vec::new();
        }
        if !other_values.is_empty() {
            // search for strings
            search_domain = search_domain.or_(Domain::or_all(
                other_values
                    .iter()
                    .map(|value| Domain::condition("display_name", "ilike", CondValue::from_value(value.clone()))),
            ));
        }
        // Python: `coids += comodel.search(search_domain, order='id').ids`
        let searched = comodel
            .search(&Value::from_vec(search_domain.iter_legacy()), 0, None, Some("id"))
            .await?;
        coids.extend(searched.ids().iter().filter_map(Id::as_i64));
        if coids.is_empty() {
            return Ok(Domain::false_());
        }
        let result = if condition.operator == "parent_of" {
            crate::models_search::parent_of_domain(&comodel_sudo.browse(coids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>()), &parent)
                .await?
        } else {
            crate::models_search::child_of_domain(&comodel_sudo.browse(coids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>()), &parent)
                .await?
        };
        // format the resulting domain
        match result {
            crate::models_search::HierarchyResult::Domain(domain) => {
                if field_name == "id" {
                    Ok(domain)
                } else {
                    Ok(condition_from(
                        field_name,
                        "any!",
                        CondValue::Domain(Box::new(domain)),
                    ))
                }
            }
            crate::models_search::HierarchyResult::Ids(ids) => Ok(condition_from(
                field_name,
                "in",
                CondValue::Set(ids),
            )),
        }
    })
}

/// The `access` operator: the record rules of the comodel
/// (`_operator_access_rule_domain`, domains.py:1929). The walks
/// `_operator_child_of_domain` / `_operator_parent_of_domain` live in
/// `models_search` now (they run `search`); this function consumes their
/// `HierarchyResult` directly.
fn _operator_access_rule_domain<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let field = condition.field(model)?;
        if condition.field_expr != field.name {
            return Err(condition._raise("The 'access' operator does not work for properties"));
        }

        let comodel = if field.name == "id" {
            model.clone()
        } else if field.ty == FieldType::Many2one {
            match field.comodel() {
                Some(comodel_name) => model.env().model(comodel_name),
                None => {
                    return Err(condition._raise("The 'access' operator works only for many2one and 'id' fields"))
                }
            }
        } else {
            return Err(condition._raise("The 'access' operator works only for many2one and 'id' fields"));
        };

        let operation = match condition.value.as_value() {
            Some(Value::Str(operation)) => operation.clone(),
            _ => String::new(),
        };
        if !matches!(operation.as_str(), "read" | "write" | "create" | "unlink") {
            return Err(condition._raise("Invalid value for 'access' operator"));
        }

        // Python: comodel = comodel.sudo(False); access_domain =
        // comodel._access_domain(operation)
        let comodel = comodel.sudo(false);
        let access_domain = comodel.access_domain(&operation).await?;
        if access_domain.is_false() {
            // no access to the comodel for any record
            return Ok(Domain::false_());
        }
        if access_domain.is_true() || comodel.env().su() {
            // access to all or edge-case for super user
            return Ok(condition_from(field.name.clone(), "!=", CondValue::from_value(Value::Bool(false))));
        }

        let field_for_predicate = field.clone();
        let operation_for_predicate = operation.clone();
        let filtered: crate::domains::domain::CustomPredicate = Arc::new(move |record: &Records| {
            let field = field_for_predicate.clone();
            let operation = operation_for_predicate.clone();
            Box::pin(async move {
                if field.name == "id" {
                    return record.sudo(false).has_access(&operation).await;
                }
                if !record.has_access("read").await? {
                    return Ok(false);
                }
                let corecord = record.sudo(true).recs(&field.name).await?;
                Ok(!corecord.is_empty() && corecord.sudo(false).has_access(&operation).await?)
            })
        });
        let field_for_optimize = field.clone();
        let optimize_func: crate::domains::domain::CustomOptimize = Arc::new(move |_custom: &DomainCustom, _model: &Records| {
            let field = field_for_optimize.clone();
            let access_domain = access_domain.clone();
            Box::pin(async move {
                Ok(condition_from(field.name.clone(), "any!", CondValue::Domain(Box::new(access_domain))))
            })
        });
        Ok(Domain::custom(None, Some(filtered), Some(optimize_func))?)
    })
}

/// `any` / `not any` on a field with `bypass_search_access`, or as superuser:
/// use the internal `any!` operator (`_optimize_any_with_rights`).
fn _optimize_any_with_rights<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let field = condition.field(model)?;
        if model.env().su() || field_bypass_search_access(field) {
            return Ok(condition_from(
                condition.field_expr.clone(),
                format!("{}!", condition.operator),
                condition.value.clone(),
            ));
        }
        Ok(Domain::Condition(condition.clone()))
    })
}

/// Avoid comodel's subquery, if it can be compared with the field directly
/// (`_optimize_m2o_bypass_comodel_id_lookup`).
fn _optimize_m2o_bypass_comodel_id_lookup<'a>(
    condition: &'a DomainCondition,
    _model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let operator = condition.operator.as_str();
        if let Some(CondValue::Domain(subdomain)) = Some(&condition.value) {
            if let Some(sub) = subdomain.as_condition() {
                if sub.field_expr == "id" && matches!(sub.operator.as_str(), "in" | "not in" | "any!" | "not any!") {
                    // We are bypassing permissions, we can transform:
                    //  a ANY (id IN X)  =>  a IN (X - {False})
                    //  a ANY (id NOT IN X)  =>  a NOT IN (X | {False})
                    //  a ANY (id ANY X)  =>  a ANY X
                    //  a ANY (id NOT ANY X)  =>  a != False AND a NOT ANY X
                    //  a NOT ANY (id IN X)  =>  a NOT IN (X - {False})
                    //  a NOT ANY (id NOT IN X)  =>  a IN (X | {False})
                    //  a NOT ANY (id ANY X)  =>  a NOT ANY X
                    //  a NOT ANY (id NOT ANY X)  =>  a = False OR a ANY X
                    let false_set = OrderedSet::new([Value::Bool(false)]);
                    let val = sub.value.clone();
                    let domain = match sub.operator.as_str() {
                        "in" => {
                            let Some(set) = set_of(&val) else {
                                return Ok(Domain::Condition(condition.clone()));
                            };
                            condition_from(condition.field_expr.clone(), "in", CondValue::Set(set.difference(&false_set)))
                        }
                        "not in" => {
                            let Some(set) = set_of(&val) else {
                                return Ok(Domain::Condition(condition.clone()));
                            };
                            condition_from(condition.field_expr.clone(), "not in", CondValue::Set(set.union(&false_set)))
                        }
                        "any!" => condition_from(condition.field_expr.clone(), "any!", val),
                        "not any!" => {
                            let not_any = condition_from(condition.field_expr.clone(), "not any!", val);
                            condition_from(condition.field_expr.clone(), "!=", CondValue::from_value(Value::Bool(false)))
                                .and_(not_any)
                        }
                        _ => unreachable!(),
                    };
                    return Ok(if operator == "not any!" { domain.not() } else { domain });
                }
            }
        }
        Ok(Domain::Condition(condition.clone()))
    })
}

/// The ordered set of a condition value, when it is one.
fn set_of(value: &CondValue) -> Option<OrderedSet> {
    match value {
        CondValue::Set(set) => Some(set.clone()),
        CondValue::Value(Value::Array(items)) | CondValue::Value(Value::Tuple(items)) => {
            Some(OrderedSet::new(items.iter().cloned()))
        }
        _ => None,
    }
}

/// For x2m fields, we always will generate a query so we can express it as
/// the "any!" operator directly (`_optimize_x2m_in_operator`) — the ids-to-
/// query step needs `_as_query` of unit orm-search.
fn _optimize_x2m_in_operator<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        if !matches!(condition.operator.as_str(), "in" | "not in") {
            return Ok(Domain::Condition(condition.clone()));
        }
        let field_expr = condition.field_expr.clone();
        let Some(mut ids) = set_of(&condition.value) else {
            return Ok(Domain::Condition(condition.clone()));
        };
        let field = condition.field(model)?;
        let Some(comodel_name) = field.comodel() else {
            return Ok(Domain::Condition(condition.clone()));
        };
        let comodel = model.env().model(comodel_name);
        let mut domain = Domain::false_();
        if ids.contains(&Value::Bool(false)) {
            // x2m in {False, ...} => x2m not any! (Domain.TRUE) or x2m in {...}
            let query = Query::new(Some(&comodel), None, None)?;
            domain = domain.or_(condition_from(field_expr.clone(), "not any!", CondValue::Query(query)));
            ids = ids.difference(&OrderedSet::new([Value::Bool(false)]));
        }
        if !ids.is_empty() {
            // x2m in ids => x2m any! (ids_as_query) — Python:
            // comodel.browse(ids)._as_query(ordered=False)
            let browse_ids: Vec<Id> = ids.iter().filter_map(Value::as_i64).map(Id::Db).collect();
            let query = comodel.browse(browse_ids)._as_query(false)?;
            domain = domain.or_(condition_from(field_expr.clone(), "any!", CondValue::Query(query)));
        }
        Ok(if condition.operator == "in" { domain } else { domain.not() })
    })
}

/// Transform `(field, 'properties', ...)` date/datetime values at the dynamic
/// level (`_optimize_properties_date_datetime`) — needs
/// `get_property_definition` (models_schema, unit orm-crud).
fn _optimize_properties_date_datetime<'a>(
    condition: &'a DomainCondition,
    model: &'a Records,
) -> BoxedFieldFuture<'a, Domain> {
    Box::pin(async move {
        let operator = condition.operator.as_str();
        if !matches!(operator, "in" | "not in" | ">" | "<" | "<=" | ">=")
            || condition.field_expr.matches('.').count() != 1
            || !matches!(&condition.value, CondValue::Value(Value::Str(_)) | CondValue::Set(_))
        {
            return Ok(Domain::Condition(condition.clone()));
        }
        // Python: definition = model.get_property_definition(condition.field_expr)
        let definition = model.get_property_definition(&condition.field_expr).await?;
        let property_type = definition.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        let value = match property_type.as_str() {
            "date" => crate::domains::temporal::_value_to_date(&condition.value, Some(model), false).await?,
            "datetime" => {
                let (converted, _offset) =
                    crate::domains::temporal::_value_to_datetime(&condition.value, Some(model), false).await?;
                converted
            }
            _ => return Ok(Domain::Condition(condition.clone())),
        };
        // we need to serialize the value as a string to be able to use with
        // properties (Python: `str(item)` of dates/datetimes)
        let value = match value {
            CondValue::Set(set) => CondValue::Set(OrderedSet::new(set.iter().map(|item| match item {
                Value::Date(_) | Value::Datetime(_) => Value::from(item.to_string()),
                other => other.clone(),
            }))),
            CondValue::Value(value @ (Value::Date(_) | Value::Datetime(_))) => {
                CondValue::Value(Value::from(value.to_string()))
            }
            other => other,
        };
        Ok(condition_from(condition.field_expr.clone(), operator.to_string(), value))
    })
}

// --------------------------------------------------
// Optimizations: nary
// --------------------------------------------------

/// Base function to merge equality conditions (`_merge_set_conditions`):
/// combine the 'in' and 'not in' conditions to a single set of values.
///
/// ```text
/// a in {1} or a in {2}  <=>  a in {1, 2}
/// a in {1, 2} and a not in {2, 5}  =>  a in {1}
/// ```
pub(crate) fn _merge_set_conditions(cls: NaryKind, conditions: &[DomainCondition]) -> Vec<Domain> {
    debug_assert!(
        conditions.iter().all(|c| matches!(c.value, CondValue::Set(_))),
        "set merge over non-set values: {conditions:?}"
    );

    // build the sets for 'in' and 'not in' conditions
    let in_sets: Vec<OrderedSet> = conditions
        .iter()
        .filter(|c| c.operator == "in")
        .map(|c| match &c.value {
            CondValue::Set(set) => set.clone(),
            _ => unreachable!(),
        })
        .collect();
    let not_in_sets: Vec<OrderedSet> = conditions
        .iter()
        .filter(|c| c.operator == "not in")
        .map(|c| match &c.value {
            CondValue::Set(set) => set.clone(),
            _ => unreachable!(),
        })
        .collect();

    // combine the sets
    let field_expr = conditions[0].field_expr.clone();
    if cls == NaryKind::And {
        if !in_sets.is_empty() {
            let merged = intersection(in_sets).difference(&union(not_in_sets));
            vec![condition_from(field_expr, "in", CondValue::Set(merged))]
        } else {
            vec![condition_from(field_expr, "not in", CondValue::Set(union(not_in_sets)))]
        }
    } else if !not_in_sets.is_empty() {
        let merged = intersection(not_in_sets).difference(&union(in_sets));
        vec![condition_from(field_expr, "not in", CondValue::Set(merged))]
    } else {
        vec![condition_from(field_expr, "in", CondValue::Set(union(in_sets)))]
    }
}

/// Merge equality conditions (`_optimize_merge_set_conditions_mono_value`).
/// Do not touch x2many fields which have a different semantic.
fn _merge_set_conditions_mono_value(
    cls: NaryKind,
    conditions: Vec<DomainCondition>,
    model: &Records,
) -> BoxedFieldFuture<'_, Vec<Domain>> {
    let result = _merge_set_conditions_mono_value_sync(cls, conditions, model);
    Box::pin(async move { result })
}

fn _merge_set_conditions_mono_value_sync(
    cls: NaryKind,
    conditions: Vec<DomainCondition>,
    model: &Records,
) -> OdooResult<Vec<Domain>> {
    let field_type = condition_field_type(&conditions[0], model)?;
    if matches!(field_type, "many2many" | "one2many" | "properties") {
        return Ok(conditions.into_iter().map(Domain::Condition).collect());
    }
    Ok(_merge_set_conditions(cls, &conditions))
}

/// Merge domains of 'in' conditions for x2many fields like for 'any'
/// operator (`_optimize_merge_set_conditions_x2many_in`).
fn _merge_set_conditions_x2many_in(
    cls: NaryKind,
    conditions: Vec<DomainCondition>,
    model: &Records,
) -> BoxedFieldFuture<'_, Vec<Domain>> {
    Box::pin(async move {
        if cls == NaryKind::And {
            return Ok(conditions.into_iter().map(Domain::Condition).collect());
        }
        let field_type = condition_field_type(&conditions[0], model)?; // gate: x2many fields only
        if !matches!(field_type, "many2many" | "one2many") {
            return Ok(conditions.into_iter().map(Domain::Condition).collect());
        }
        Ok(_merge_set_conditions(cls, &conditions))
    })
}

/// Merge domains of 'not in' conditions for x2many fields like for 'not any'
/// operator (`_optimize_merge_set_conditions_x2many_not_in`).
fn _merge_set_conditions_x2many_not_in(
    cls: NaryKind,
    conditions: Vec<DomainCondition>,
    model: &Records,
) -> BoxedFieldFuture<'_, Vec<Domain>> {
    Box::pin(async move {
        if cls == NaryKind::Or {
            return Ok(conditions.into_iter().map(Domain::Condition).collect());
        }
        let field_type = condition_field_type(&conditions[0], model)?; // gate: x2many fields only
        if !matches!(field_type, "many2many" | "one2many") {
            return Ok(conditions.into_iter().map(Domain::Condition).collect());
        }
        Ok(_merge_set_conditions(cls, &conditions))
    })
}

/// Merge domains of 'any' conditions for relational fields (`_merge_any`).
/// This will lead to a smaller number of sub-queries which are equivalent:
///
/// ```text
/// a any (f = 8) or a any (g = 5)  <=>  a any (f = 8 or g = 5)     (for all fields)
/// a any (f = 8) and a any (g = 5)  <=>  a any (f = 8 and g = 5)   (for many2one fields only)
/// ```
fn _merge_any(
    cls: NaryKind,
    conditions: Vec<DomainCondition>,
    model: &Records,
) -> BoxedFieldFuture<'_, Vec<Domain>> {
    Box::pin(async move {
        let field_type = condition_field_type(&conditions[0], model)?;
        if field_type != "many2one" && cls == NaryKind::And {
            return Ok(conditions.into_iter().map(Domain::Condition).collect());
        }
        _merge_any_not_any(conditions, |values| Domain::Nary(NaryDomain::new(cls, values)))
    })
}

/// Merge domains of 'not any' conditions for relational fields
/// (`_merge_not_any`):
///
/// ```text
/// a not any (f = 1) or a not any (g = 5) => a not any (f = 1 and g = 5)   (for many2one fields only)
/// a not any (f = 1) and a not any (g = 5) => a not any (f = 1 or g = 5)   (for all fields)
/// ```
fn _merge_not_any(
    cls: NaryKind,
    conditions: Vec<DomainCondition>,
    model: &Records,
) -> BoxedFieldFuture<'_, Vec<Domain>> {
    Box::pin(async move {
        let field_type = condition_field_type(&conditions[0], model)?;
        if field_type != "many2one" && cls == NaryKind::Or {
            return Ok(conditions.into_iter().map(Domain::Condition).collect());
        }
        _merge_any_not_any(conditions, |values| {
            Domain::Nary(NaryDomain::new(cls.inverse(), values))
        })
    })
}

/// The shared body of [`_merge_any`] and [`_merge_not_any`]: merge the
/// conditions whose value is a domain under one sub-domain built by
/// `make_sub_domain`.
fn _merge_any_not_any(
    conditions: Vec<DomainCondition>,
    make_sub_domain: impl Fn(Vec<Domain>) -> Domain,
) -> OdooResult<Vec<Domain>> {
    let (merge_conditions, other_conditions): (Vec<DomainCondition>, Vec<DomainCondition>) =
        conditions.into_iter().partition(|c| matches!(c.value, CondValue::Domain(_)));
    if merge_conditions.len() < 2 {
        return Ok(merge_conditions.into_iter().chain(other_conditions).map(Domain::Condition).collect());
    }
    let base = &merge_conditions[0];
    let values: Vec<Domain> = merge_conditions
        .iter()
        .map(|c| match &c.value {
            CondValue::Domain(d) => (**d).clone(),
            _ => unreachable!(),
        })
        .collect();
    let sub_domain = make_sub_domain(values);
    let mut result = vec![condition_from(
        base.field_expr.clone(),
        base.operator.clone(),
        CondValue::Domain(Box::new(sub_domain)),
    )];
    result.extend(other_conditions.into_iter().map(Domain::Condition));
    Ok(result)
}

/// Merge (adjacent) conditions that are the same (`_optimize_same_conditions`):
/// quick optimization for some conditions, just compare if we have the same
/// condition twice.
fn _optimize_same_conditions<'a>(
    _cls: NaryKind,
    conditions: &'a [Domain],
    _model: &'a Records,
) -> BoxedFieldFuture<'a, Vec<Domain>> {
    Box::pin(async move {
        // check if we need to create a new list (this is usually not the case)
        let mut prev: Option<&Domain> = None;
        let mut needs_work = false;
        for condition in conditions {
            if prev.map_or(false, |p| p == condition) {
                needs_work = true;
                break;
            }
            prev = Some(condition);
        }
        if !needs_work {
            return Ok(conditions.to_vec());
        }
        let mut result: Vec<Domain> = Vec::new();
        for condition in conditions {
            if result.last().map_or(true, |p| p != condition) {
                result.push(condition.clone());
            }
        }
        Ok(result)
    })
}

/// Sorting key for nary domains so that similar operators are grouped
/// together (`_optimize_nary_sort_key`).
///
/// 1. Field name (non-simple conditions are sorted at the end)
/// 2. Operator type (equality, inequality, existence, string comparison, other)
/// 3. Operator
///
/// Sorting allows to have the same optimized domain for equivalent
/// conditions. For debugging, it eases to find conditions on fields. The
/// generated SQL will be ordered by field name so that database caching can
/// be applied more frequently.
pub(crate) fn _optimize_nary_sort_key(domain: &Domain) -> (String, String, String) {
    if let Some(condition) = domain.as_condition() {
        // group the same field and same operator together
        let operator = &condition.operator;
        let positive_op = NEGATIVE_CONDITION_OPERATORS.get(operator.as_str()).copied().unwrap_or(operator.as_str());
        let order = if positive_op == "in" {
            "0in"
        } else if positive_op == "any" {
            "1any"
        } else if positive_op == "any!" {
            "2any"
        } else if positive_op.ends_with("like") {
            "like"
        } else {
            positive_op
        };
        (condition.field_expr.clone(), order.to_string(), operator.clone())
    } else if matches!(domain, Domain::Not(_) | Domain::Nary(_)) {
        // in python; '~' > any letter
        ("~".to_string(), String::new(), nary_operator_of(domain).to_string())
    } else {
        ("~".to_string(), "~".to_string(), domain_class_name(domain).to_string())
    }
}

fn nary_operator_of(domain: &Domain) -> &'static str {
    match domain {
        Domain::Not(_) => "!",
        Domain::Nary(nary) => nary.kind.operator(),
        _ => "~",
    }
}

fn domain_class_name(domain: &Domain) -> &'static str {
    match domain {
        Domain::Bool(_) => "DomainBool",
        Domain::Custom(_) => "DomainCustom",
        _ => "Domain",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::operators::OptimizationLevel;
    use crate::fields::FieldDef;
    use crate::environments::Environment;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use odoo_tools::sql::SQL;
    use std::sync::Arc as StdArc;

    fn cond(field: &str, operator: &str, value: impl Into<CondValue>) -> DomainCondition {
        DomainCondition::new(field, operator, value.into())
    }

    fn set(items: &[i64]) -> CondValue {
        CondValue::Set(OrderedSet::new(items.iter().map(|v| Value::Int(*v))))
    }

    fn sql_value() -> CondValue {
        CondValue::Sql(SQL::new("x").unwrap())
    }

    fn as_condition(domain: &Domain) -> &DomainCondition {
        domain.as_condition().expect("expected a condition")
    }

    /// A registry with a test model and its comodels; the test conditions use
    /// its fields ('a' char, 'flag' boolean, 'sel' selection, 'due' required
    /// date with a NOT NULL, 'partner_id' many2one, 'line_ids' one2many,
    /// 'tag_ids' many2many).
    fn model() -> Records {
        let mut registry = Registry::init("optimize_test_db", Vec::new());
        let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("a".into(), FieldDef::char("a"));
        class.fields.insert("flag".into(), FieldDef::boolean("flag"));
        class.fields.insert(
            "sel".into(),
            FieldDef::selection(
                "sel",
                SelectionSpec::Static(vec![("draft".into(), "Draft".into()), ("done".into(), "Done".into())]),
            ),
        );
        let mut due = FieldDef::date("due");
        due.required = Some(true);
        class.fields.insert("due".into(), due);
        class.fields.insert("partner_id".into(), FieldDef::many2one("partner_id", "res.partner"));
        class.fields.insert("line_ids".into(), FieldDef::one2many("line_ids", "res.partner", "partner_id"));
        class.fields
            .insert("tag_ids".into(), FieldDef::many2many("tag_ids", "res.tag", "test_rel", "c1", "c2"));
        registry.models.insert("test.model".into(), StdArc::new(class));

        let mut comodel = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        comodel.fields.insert("id".into(), FieldDef::id());
        registry.models.insert("res.partner".into(), StdArc::new(comodel));
        let mut tags = ModelClass::new("res.tag", ModelMeta::new("res.tag"));
        tags.fields.insert("id".into(), FieldDef::id());
        registry.models.insert("res.tag".into(), StdArc::new(tags));
        registry.not_null_fields.insert(("test.model".into(), "due".into()));

        let registry = StdArc::new(registry);
        let env = Environment::detached(StdArc::clone(&registry));
        env.model("test.model")
    }

    #[test]
    fn operator_equal_if_value() {
        let model = model();
        // a =? False  <=>  True
        let condition = cond("a", "=?", CondValue::from_value(Value::Bool(false)));
        let domain = futures::executor::block_on(_operator_equal_if_value(&condition, &model)).unwrap();
        assert_eq!(domain, Domain::true_());
        // a =? 5  <=>  a = 5
        let condition = cond("a", "=?", CondValue::from_value(Value::Int(5)));
        let domain = futures::executor::block_on(_operator_equal_if_value(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "=");
        assert_eq!(c.value.as_value(), Some(&Value::Int(5)));
    }

    #[test]
    fn operator_equal_as_in() {
        let model = model();
        // ('a', '=', [1, 2]) → ('a', 'in', {1, 2}) (with the warning)
        let condition = cond("a", "=", CondValue::from_value(Value::from_vec([Value::Int(1), Value::Int(2)])));
        let domain = futures::executor::block_on(_operator_equal_as_in(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2));
        // ('a', '!=', []) → ('a', 'not in', {False})
        let condition = cond("a", "!=", CondValue::from_value(Value::Array(vec![])));
        let domain = futures::executor::block_on(_operator_equal_as_in(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "not in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.contains(&Value::Bool(false)) && s.len() == 1));
        // ('a', '=', SQL("x")) → ('a', 'in', SQL("(x)"))
        let condition = cond("a", "=", sql_value());
        let domain = futures::executor::block_on(_operator_equal_as_in(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Sql(s) if s.sql_tuple().0 == "(x)"));
        // ('a', '=', 1) → ('a', 'in', {1})
        let condition = cond("a", "=", CondValue::from_value(Value::Int(1)));
        let domain = futures::executor::block_on(_operator_equal_as_in(&condition, &model)).unwrap();
        assert!(matches!(&as_condition(&domain).value, CondValue::Set(s) if s.len() == 1));
    }

    #[test]
    fn optimize_in_set() {
        let model = model();
        // ('a', 'in', {1}) unchanged
        let condition = cond("a", "in", set(&[1]));
        assert_eq!(
            futures::executor::block_on(_optimize_in_set(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
        // ('a', 'in', SQL) → ('a', 'any', SQL)
        let condition = cond("a", "in", sql_value());
        let domain = futures::executor::block_on(_optimize_in_set(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).operator, "any");
        // ('a', 'not in', SQL) → ('a', 'not any', SQL)
        let condition = cond("a", "not in", sql_value());
        let domain = futures::executor::block_on(_optimize_in_set(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).operator, "not any");
        // ('a', 'in', []) → False
        let condition = cond("a", "in", CondValue::Value(Value::Array(vec![])));
        assert_eq!(futures::executor::block_on(_optimize_in_set(&condition, &model)).unwrap(), Domain::false_());
        // ('a', 'not in', []) → True
        let condition = cond("a", "not in", CondValue::Value(Value::Array(vec![])));
        assert_eq!(futures::executor::block_on(_optimize_in_set(&condition, &model)).unwrap(), Domain::true_());
        // ('a', 'in', 1) → ('a', 'in', {1})
        let condition = cond("a", "in", CondValue::from_value(Value::Int(1)));
        let domain = futures::executor::block_on(_optimize_in_set(&condition, &model)).unwrap();
        assert!(matches!(&as_condition(&domain).value, CondValue::Set(s) if s.len() == 1));
    }

    #[test]
    fn optimize_any_domain() {
        let model = model();
        // ('a', 'any', SQL) → ('a', 'any!', SQL)
        let condition = cond("a", "any", sql_value());
        let domain = futures::executor::block_on(_optimize_any_domain(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).operator, "any!");
        // ('a', 'not any', SQL) → ('a', 'not any!', SQL)
        let condition = cond("a", "not any", sql_value());
        let domain = futures::executor::block_on(_optimize_any_domain(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).operator, "not any!");
        // ('a', 'any!', SQL) unchanged
        let condition = cond("a", "any!", sql_value());
        assert_eq!(
            futures::executor::block_on(_optimize_any_domain(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
    }

    #[test]
    fn like_str_validation() {
        let model = model();
        // ('a', 'like', 'abc') unchanged
        let condition = cond("a", "like", CondValue::from_value(Value::from("abc")));
        assert_eq!(
            futures::executor::block_on(_optimize_like_str(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
        // ('a', 'ilike', 3) → ('a', 'ilike', '3')
        let condition = cond("a", "ilike", CondValue::from_value(Value::Int(3)));
        let domain = futures::executor::block_on(_optimize_like_str(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).value.as_value(), Some(&Value::from("3")));
        // ('a', '=like', 3) → TypeError
        let condition = cond("a", "=like", CondValue::from_value(Value::Int(3)));
        assert!(futures::executor::block_on(_optimize_like_str(&condition, &model)).is_err());
        // ('a', 'like', SQL) → TypeError
        let condition = cond("a", "like", sql_value());
        assert!(futures::executor::block_on(_optimize_like_str(&condition, &model)).is_err());
        // ('a', 'like', '') → TRUE (non-relational char field: result
        // True — like with an empty pattern matches everything)
        let condition = cond("a", "like", CondValue::from_value(Value::from("")));
        assert_eq!(futures::executor::block_on(_optimize_like_str(&condition, &model)).unwrap(), Domain::true_());
        // ('partner_id', 'like', '') → ('partner_id', '!=', False) (relational)
        let condition = cond("partner_id", "like", CondValue::from_value(Value::from("")));
        let domain = futures::executor::block_on(_optimize_like_str(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "!=");
        assert_eq!(c.value.as_value(), Some(&Value::Bool(false)));
    }

    #[test]
    fn boolean_in() {
        let model = model();
        // ('flag', 'in', [True]) unchanged
        let condition = cond("flag", "in", CondValue::from_value(Value::from_vec([Value::Bool(true)])));
        assert_eq!(
            futures::executor::block_on(_optimize_boolean_in(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
        // ('flag', 'in', [False]) → ('flag', 'not in', [True])
        let condition = cond("flag", "in", CondValue::from_value(Value::from_vec([Value::Bool(false)])));
        let domain = futures::executor::block_on(_optimize_boolean_in(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "not in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.contains(&Value::Bool(true))));
        // ('flag', 'not in', [False]) → ('flag', 'in', [True])
        let condition = cond("flag", "not in", CondValue::from_value(Value::from_vec([Value::Bool(false)])));
        let domain = futures::executor::block_on(_optimize_boolean_in(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).operator, "in");
        // parse non-bool values: ('flag', 'in', ['t', 'f']) → {True, False}
        let condition = cond(
            "flag",
            "in",
            CondValue::from_value(Value::from_vec([Value::from("t"), Value::from("f")])),
        );
        let domain = futures::executor::block_on(_optimize_boolean_in(&condition, &model)).unwrap();
        assert!(matches!(&as_condition(&domain).value, CondValue::Set(s) if s.len() == 2));
        // not a collection: raise
        let condition = cond("flag", "=", CondValue::from_value(Value::Bool(true)));
        assert!(futures::executor::block_on(_optimize_boolean_in(&condition, &model)).is_err());
    }

    #[test]
    fn boolean_in_all() {
        let model = model();
        // flag in [True, False] => True
        let condition = cond(
            "flag",
            "in",
            CondValue::from_value(Value::from_vec([Value::Bool(true), Value::Bool(false)])),
        );
        assert_eq!(
            futures::executor::block_on(_optimize_boolean_in_all(&condition, &model)).unwrap(),
            Domain::true_()
        );
        // flag not in [True, False] => False
        let condition = cond(
            "flag",
            "not in",
            CondValue::from_value(Value::from_vec([Value::Bool(true), Value::Bool(false)])),
        );
        assert_eq!(
            futures::executor::block_on(_optimize_boolean_in_all(&condition, &model)).unwrap(),
            Domain::false_()
        );
        // flag in [True] unchanged
        let condition = cond("flag", "in", CondValue::from_value(Value::from_vec([Value::Bool(true)])));
        assert_eq!(
            futures::executor::block_on(_optimize_boolean_in_all(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
    }

    #[test]
    fn optimize_type_selection() {
        let model = model();
        // ('sel', 'not in', {'draft'}) → ('sel', 'in', {'done', False})
        let condition = cond("sel", "not in", CondValue::Set(OrderedSet::new([Value::from("draft")])));
        let domain = futures::executor::block_on(_optimize_type_selection(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "in");
        let CondValue::Set(values) = &c.value else { panic!("expected a set") };
        assert!(values.contains(&Value::from("done")));
        assert!(values.contains(&Value::Bool(false)));
        assert!(!values.contains(&Value::from("draft")));
        // ('sel', 'in', ...) unchanged
        let condition = cond("sel", "in", CondValue::Set(OrderedSet::new([Value::from("draft")])));
        assert_eq!(
            futures::executor::block_on(_optimize_type_selection(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
        // ('sel', 'not in', {False}) → unchanged (not in [False] stays)
        let condition = cond("sel", "not in", CondValue::Set(OrderedSet::new([Value::Bool(false)])));
        assert_eq!(
            futures::executor::block_on(_optimize_type_selection(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
        // path: ('sel.x', 'not in', ...) unchanged
        let condition = cond("sel.x", "not in", CondValue::Set(OrderedSet::new([Value::from("draft")])));
        assert_eq!(
            futures::executor::block_on(_optimize_type_selection(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
    }

    #[tokio::test]
    async fn optimize_in_required() {
        let model = model();
        // ('due', 'in', {1, False}) on a required NOT-NULL date field:
        // → ('due', 'in', {1}) (the null check is removed)
        let condition = cond("due", "in", CondValue::Set(OrderedSet::new([Value::Int(1), Value::Bool(false)])));
        let domain = _optimize_in_required(&condition, &model).await.unwrap();
        let c = as_condition(&domain);
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 1 && s.contains(&Value::Int(1))));
        // ('a', 'in', {1, False}) on a char field (falsy ''): unchanged
        let condition = cond("a", "in", CondValue::Set(OrderedSet::new([Value::Int(1), Value::Bool(false)])));
        assert_eq!(
            _optimize_in_required(&condition, &model).await.unwrap(),
            Domain::Condition(condition.clone())
        );
    }

    /// `[('sel', '=', x), ('partner_id', '=', False), ('id', '!=', False)]`
    /// (account's `_number_unlinked_journal`): the `id` leaf must not break
    /// the set-condition merge.
    #[tokio::test]
    async fn id_not_false_in_a_search_domain() {
        // the account wizard's fixture: account.journal with type,
        // bank_account_id, name, code, company_id; superuser, allowed companies
        let mut registry = Registry::init("repro_db", Vec::new());
        let mut class = ModelClass::new("account.journal", ModelMeta::new("account.journal"));
        for (name, mut field) in [
            ("id", FieldDef::id()),
            ("type", FieldDef::char("type")),
            ("bank_account_id", FieldDef::many2one("bank_account_id", "res.partner.bank")),
            ("name", FieldDef::char("name")),
            ("code", FieldDef::char("code")),
            ("company_id", FieldDef::many2one("company_id", "res.company")),
        ] {
            field.setup_attrs("account.journal", name);
            class.fields.insert(name.into(), field);
        }
        registry.models.insert("account.journal".into(), StdArc::new(class));
        for model_name in ["res.partner.bank", "res.company", "res.users"] {
            let mut other = ModelClass::new(model_name, ModelMeta::new(model_name));
            other.fields.insert("id".into(), FieldDef::id());
            registry.models.insert(model_name.into(), StdArc::new(other));
        }
        let mut moves = ModelClass::new("account.move", ModelMeta::new("account.move"));
        moves.fields.insert("id".into(), FieldDef::id());
        let mut journal_id = FieldDef::many2one("journal_id", "account.journal");
        journal_id.setup_attrs("account.move", "journal_id");
        moves.fields.insert("journal_id".into(), journal_id);
        registry.models.insert("account.move".into(), StdArc::new(moves));
        let mut context = Object::new();
        context.insert("allowed_company_ids".to_string(), Value::from_vec([Value::Int(1)]));
        let env = Environment::new(
            odoo::sql_db::Cursor::null("repro_db"),
            crate::utils::SUPERUSER_ID,
            context,
            true,
            StdArc::new(registry),
        )
        .expect("fixture environment");
        let model = env.model("account.journal");
        // through search_count, like `_number_unlinked_journal`
        let leaf =
            |f: &str, op: &str, val: Value| Value::from_vec([Value::from(f), Value::from(op), val]);
        let domain = Value::from_vec([
            leaf("type", "=", Value::from("bank")),
            leaf("bank_account_id", "=", Value::Bool(false)),
            leaf("id", "!=", Value::Bool(false)),
        ]);
        let count = model.search_count(&domain, None).await.unwrap();
        // the fixture cursor returns no rows
        assert_eq!(count, 0);
        // `[('journal_id', '!=', False), ('journal_id.type', '=', 'bank')]`
        // (`default_linked_journal_id`): the 'not in' condition and the 'any'
        // condition of the same field must not be merged as a set
        let domain = Value::from_vec([
            leaf("journal_id", "!=", Value::Bool(false)),
            leaf("journal_id.type", "=", Value::from("bank")),
        ]);
        let count = env.model("account.move").search_count(&domain, None).await.unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn any_with_rights() {
        let model = model();
        // the detached environment is superuser: any → any!
        let condition = cond(
            "partner_id",
            "any",
            CondValue::Domain(Box::new(Domain::Condition(cond("x", "=", CondValue::from_value(Value::Int(1)))))),
        );
        let domain = futures::executor::block_on(_optimize_any_with_rights(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).operator, "any!");
        // not any → not any!
        let condition = cond("partner_id", "not any", sql_value());
        let domain = futures::executor::block_on(_optimize_any_with_rights(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).operator, "not any!");
    }

    #[test]
    fn m2o_bypass_comodel_id_lookup() {
        let model = model();
        // a ANY! (id IN {1, 2})  =>  a IN {1, 2}
        let condition = cond(
            "partner_id",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond("id", "in", set(&[1, 2]))))),
        );
        let domain = futures::executor::block_on(_optimize_m2o_bypass_comodel_id_lookup(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2));
        // a NOT ANY! (id IN {1, 2})  =>  ~a IN {1, 2}
        let condition = cond(
            "partner_id",
            "not any!",
            CondValue::Domain(Box::new(Domain::Condition(cond("id", "in", set(&[1, 2]))))),
        );
        let domain = futures::executor::block_on(_optimize_m2o_bypass_comodel_id_lookup(&condition, &model)).unwrap();
        assert!(domain.as_not().is_some() || as_condition(&domain).operator == "not in");
        // a ANY! (id NOT IN {1})  =>  a NOT IN {1, False}
        let condition = cond(
            "partner_id",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond("id", "not in", set(&[1]))))),
        );
        let domain = futures::executor::block_on(_optimize_m2o_bypass_comodel_id_lookup(&condition, &model)).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "not in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2 && s.contains(&Value::Bool(false))));
        // a ANY! (id ANY! X)  =>  a ANY! X
        let condition = cond(
            "partner_id",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond(
                "id",
                "any!",
                CondValue::Domain(Box::new(Domain::Condition(cond("x", "=", CondValue::from_value(Value::Int(1)))))),
            )))),
        );
        let domain = futures::executor::block_on(_optimize_m2o_bypass_comodel_id_lookup(&condition, &model)).unwrap();
        assert_eq!(as_condition(&domain).operator, "any!");
        // a ANY! (id NOT ANY! X)  =>  a != False AND a NOT ANY! X
        let condition = cond(
            "partner_id",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond(
                "id",
                "not any!",
                CondValue::Domain(Box::new(Domain::Condition(cond("x", "=", CondValue::from_value(Value::Int(1)))))),
            )))),
        );
        let domain = futures::executor::block_on(_optimize_m2o_bypass_comodel_id_lookup(&condition, &model)).unwrap();
        let nary = domain.as_nary().expect("an AND of two conditions");
        assert_eq!(nary.kind, NaryKind::And);
        assert_eq!(nary.children.len(), 2);
        // non-id sub-conditions unchanged
        let condition = cond(
            "partner_id",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond("x", "in", set(&[1]))))),
        );
        assert_eq!(
            futures::executor::block_on(_optimize_m2o_bypass_comodel_id_lookup(&condition, &model)).unwrap(),
            Domain::Condition(condition.clone())
        );
    }

    #[test]
    fn merge_set_conditions_basics() {
        let a1 = cond("a", "in", set(&[1]));
        let a2 = cond("a", "in", set(&[2]));
        let a25 = cond("a", "not in", set(&[2, 5]));
        // a in {1} or a in {2}  <=>  a in {1, 2}
        let merged = _merge_set_conditions(NaryKind::Or, &[a1.clone(), a2.clone()]);
        assert_eq!(merged.len(), 1);
        let c = merged[0].as_condition().unwrap();
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2));
        // a in {1, 2} and a not in {2, 5}  =>  a in {1}
        let a12 = cond("a", "in", set(&[1, 2]));
        let merged = _merge_set_conditions(NaryKind::And, &[a12, a25.clone()]);
        assert_eq!(merged.len(), 1);
        let c = merged[0].as_condition().unwrap();
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.contains(&Value::Int(1)) && s.len() == 1));
        // a in {1} or a not in {2, 5}  =>  a not in {2, 5} - {1}
        let merged = _merge_set_conditions(NaryKind::Or, &[a1, a25]);
        let c = merged[0].as_condition().unwrap();
        assert_eq!(c.operator, "not in");
        assert!(matches!(
            &c.value,
            CondValue::Set(s)
                if s.contains(&Value::Int(2)) && s.contains(&Value::Int(5)) && !s.contains(&Value::Int(1))
        ));
    }

    #[tokio::test]
    async fn merge_set_conditions_mono_value_on_char() {
        let model = model();
        // the field 'a' is a char: the sets merge
        let conditions = vec![cond("a", "in", set(&[1])), cond("a", "in", set(&[2]))];
        let merged = _merge_set_conditions_mono_value(NaryKind::Or, conditions, &model).await.unwrap();
        assert_eq!(merged.len(), 1);
        let c = merged[0].as_condition().unwrap();
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2));
    }

    #[tokio::test]
    async fn merge_set_conditions_mono_value_skips_x2many() {
        let model = model();
        // the field 'tag_ids' is a many2many: untouched
        let conditions = vec![cond("tag_ids", "in", set(&[1])), cond("tag_ids", "in", set(&[2]))];
        let merged = _merge_set_conditions_mono_value(NaryKind::Or, conditions, &model).await.unwrap();
        assert_eq!(merged.len(), 2);
    }

    #[tokio::test]
    async fn merge_set_conditions_x2many_gates() {
        let model = model();
        let or_conditions = vec![cond("tag_ids", "in", set(&[1])), cond("tag_ids", "in", set(&[2]))];
        // OR on a many2many: merged
        let merged = _merge_set_conditions_x2many_in(NaryKind::Or, or_conditions.clone(), &model).await.unwrap();
        assert_eq!(merged.len(), 1);
        // AND on a many2many: untouched
        let and_conditions = vec![cond("tag_ids", "in", set(&[1])), cond("tag_ids", "in", set(&[2]))];
        let merged = _merge_set_conditions_x2many_in(NaryKind::And, and_conditions, &model).await.unwrap();
        assert_eq!(merged.len(), 2);
        // 'not in' with OR on a many2many: untouched
        let not_in = vec![cond("tag_ids", "not in", set(&[1])), cond("tag_ids", "not in", set(&[2]))];
        let merged = _merge_set_conditions_x2many_not_in(NaryKind::Or, not_in, &model).await.unwrap();
        assert_eq!(merged.len(), 2);
        // 'not in' with AND on a many2many: merged
        let not_in = vec![cond("tag_ids", "not in", set(&[1])), cond("tag_ids", "not in", set(&[2]))];
        let merged = _merge_set_conditions_x2many_not_in(NaryKind::And, not_in, &model).await.unwrap();
        assert_eq!(merged.len(), 1);
    }

    #[tokio::test]
    async fn merge_any_gates() {
        let model = model();
        // two 'partner_id any' domains on a many2one, with AND: merged into
        // one sub-domain
        let conditions = vec![
            cond(
                "partner_id",
                "any",
                CondValue::Domain(Box::new(Domain::Condition(cond("x", "=", CondValue::from_value(Value::Int(1)))))),
            ),
            cond(
                "partner_id",
                "any",
                CondValue::Domain(Box::new(Domain::Condition(cond("y", "=", CondValue::from_value(Value::Int(5)))))),
            ),
        ];
        let merged = _merge_any(NaryKind::And, conditions, &model).await.unwrap();
        assert_eq!(merged.len(), 1);
        let c = merged[0].as_condition().unwrap();
        assert_eq!(c.operator, "any");
        let CondValue::Domain(sub) = &c.value else { panic!("expected a domain") };
        let nary = sub.as_nary().expect("an AND of the two sub-conditions");
        assert_eq!(nary.children.len(), 2);
        // two 'line_ids any' domains (one2many) with AND: untouched
        let conditions = vec![
            cond(
                "line_ids",
                "any",
                CondValue::Domain(Box::new(Domain::Condition(cond("x", "=", CondValue::from_value(Value::Int(1)))))),
            ),
            cond(
                "line_ids",
                "any",
                CondValue::Domain(Box::new(Domain::Condition(cond("y", "=", CondValue::from_value(Value::Int(5)))))),
            ),
        ];
        let merged = _merge_any(NaryKind::And, conditions, &model).await.unwrap();
        assert_eq!(merged.len(), 2);
        // 'not any' with OR on a many2one: merged with the INVERSE
        let conditions = vec![
            cond(
                "partner_id",
                "not any",
                CondValue::Domain(Box::new(Domain::Condition(cond("x", "=", CondValue::from_value(Value::Int(1)))))),
            ),
            cond(
                "partner_id",
                "not any",
                CondValue::Domain(Box::new(Domain::Condition(cond("y", "=", CondValue::from_value(Value::Int(5)))))),
            ),
        ];
        let merged = _merge_not_any(NaryKind::Or, conditions, &model).await.unwrap();
        assert_eq!(merged.len(), 1);
        let c = merged[0].as_condition().unwrap();
        let CondValue::Domain(sub) = &c.value else { panic!("expected a domain") };
        // `a not any (x) or a not any (y)` ⇒ `a not any (x AND y)` for a
        // many2one: the sub-domain is the INVERSE of the OR, i.e. an AND
        assert_eq!(sub.as_nary().expect("an AND").kind, NaryKind::And);
    }

    #[tokio::test]
    async fn nary_condition_optimization_adapter() {
        let model = model();
        // groups the adjacent same-field 'in' conditions of an OR and merges
        // them (the field 'a' is a char, so the mono-value merge applies)
        let domains = vec![
            Domain::Condition(cond("a", "in", set(&[1]))),
            Domain::Condition(cond("a", "in", set(&[2]))),
            Domain::Condition(cond("b", "in", set(&[9]))),
        ];
        let merge = nary_condition_optimization(&["in", "not in"], None, _merge_set_conditions_mono_value);
        let result = merge(NaryKind::Or, &domains, &model).await.unwrap();
        assert_eq!(result.len(), 2);
        let c = result[0].as_condition().unwrap();
        assert_eq!(c.field_expr, "a");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2));
        // a single condition per field: unchanged
        let single = vec![domains[2].clone()];
        let result = merge(NaryKind::Or, &single, &model).await.unwrap();
        assert_eq!(result.len(), 1);
    }

    #[tokio::test]
    async fn same_conditions_merge() {
        let model = model();
        let conditions = vec![
            Domain::Condition(cond("a", "=", CondValue::from_value(Value::Int(1)))),
            Domain::Condition(cond("a", "=", CondValue::from_value(Value::Int(1)))),
            Domain::Condition(cond("b", "=", CondValue::from_value(Value::Int(2)))),
        ];
        let result = _optimize_same_conditions(NaryKind::And, &conditions, &model).await.unwrap();
        assert_eq!(result.len(), 2);
        // no duplicates: same list
        let conditions = vec![
            Domain::Condition(cond("a", "=", CondValue::from_value(Value::Int(1)))),
            Domain::Condition(cond("b", "=", CondValue::from_value(Value::Int(2)))),
        ];
        let result = _optimize_same_conditions(NaryKind::And, &conditions, &model).await.unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn nary_sort_key() {
        let mut domains = vec![
            Domain::Condition(cond("b", "like", CondValue::from_value(Value::from("x")))),
            Domain::Condition(cond("a", "in", set(&[1]))),
            Domain::not_of(Domain::true_()),
            Domain::Condition(cond(
                "a",
                "any",
                CondValue::Domain(Box::new(Domain::Condition(cond("x", "=", CondValue::from_value(Value::Int(1)))))),
            )),
            Domain::Condition(cond("a", "=", CondValue::from_value(Value::Int(3)))),
        ];
        domains.sort_by_key(_optimize_nary_sort_key);
        let order: Vec<&str> = domains
            .iter()
            .map(|d| d.as_condition().map(|c| c.field_expr.as_str()).unwrap_or("~"))
            .collect();
        assert_eq!(order, ["a", "a", "a", "b", "~"]); // field, then operator type
        // the two 'a' conditions: 'in' (0in) before 'any' (1any) before '='
        let kinds: Vec<&str> = domains
            .iter()
            .filter_map(|d| d.as_condition().map(|c| c.operator.as_str()))
            .collect();
        assert_eq!(kinds, ["in", "any", "=", "like"]);
    }

    #[test]
    fn registry_tables() {
        // CONDITION_OPERATORS carries the operators the optimizations register
        assert!(crate::domains::operators::CONDITION_OPERATORS.contains("=?"));
        assert!(crate::domains::operators::CONDITION_OPERATORS.contains("parent_of"));
        assert!(crate::domains::operators::CONDITION_OPERATORS.contains("access"));
        // the tables have entries at every level
        for level in [OptimizationLevel::Basic, OptimizationLevel::DynamicValues, OptimizationLevel::Full] {
            assert!(!registered_optimizations(level, "any").is_empty());
        }
        assert!(!registered_optimizations(OptimizationLevel::Basic, "=").is_empty());
        assert!(!registered_optimizations(OptimizationLevel::Basic, "boolean").is_empty());
        assert!(!registered_optimizations(OptimizationLevel::Full, "many2one").is_empty());
    }
}
