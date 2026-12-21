//! The optimization machinery of `odoo/orm/domains.py` (unit: orm-domain):
//! the registration tables of the condition and nary optimizations (Python
//! builds them with the `operator_optimization`, `field_type_optimization`,
//! `nary_optimization` and `nary_condition_optimization` decorators), the
//! nary sort key, and the optimizations themselves.
//!
//! The optimizations that only manipulate values are fully ported; the ones
//! that need the ORM field objects (`crate::fields::FieldDef`, unit orm-core)
//! carry a `todo!()` at the field-access line.

use std::sync::Arc;

use indexmap::IndexMap;
use once_cell::sync::Lazy;

use odoo::prelude::*;

use super::domain::{condition_from, Domain, DomainCondition, NaryDomain, NaryKind};
use super::operators::{
    NEGATIVE_CONDITION_OPERATORS, _INVERSE_OPERATOR, OptimizationLevel,
};
use super::value::{intersection, union, CondValue, OrderedSet};
use super::temporal::{
    _optimize_type_date, _optimize_type_date_relative, _optimize_type_datetime, _optimize_type_datetime_relative,
};
use crate::query::ModelRef;

/// `(condition, model) -> Domain`: one registered condition optimization
/// (`ConditionOptimization`).
pub(crate) type ConditionOptimization = fn(&DomainCondition, &ModelRef) -> OdooResult<Domain>;

/// `(nary kind, children, model) -> children`: one registered merge of nary
/// children (`MergeOptimization`).
pub(crate) type MergeOptimization =
    Arc<dyn Fn(NaryKind, &[Domain], &ModelRef) -> OdooResult<Vec<Domain>> + Send + Sync>;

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

/// The type of the field of a condition (`condition._field(model).type`) —
/// needs the field definitions of unit orm-core.
pub(crate) fn condition_field_type(_condition: &DomainCondition, _model: &ModelRef) -> OdooResult<&'static str> {
    todo!("TODO(port): orm/domains.py:956 needs crate::fields::FieldDef (unit orm-core)")
}

/// The name of the field of a condition (`condition._field(model).name`) —
/// needs the field definitions of unit orm-core.
pub(crate) fn condition_field_name(_condition: &DomainCondition, _model: &ModelRef) -> OdooResult<String> {
    todo!("TODO(port): orm/domains.py:956 needs crate::fields::FieldDef (unit orm-core)")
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
    optimization: fn(NaryKind, Vec<DomainCondition>, &ModelRef) -> OdooResult<Vec<Domain>>,
) -> MergeOptimization {
    Arc::new(move |cls: NaryKind, domains: &[Domain], model: &ModelRef| {
        // trick: result remains None until an optimization is applied, after
        // which it becomes the optimization of domains[:index]
        let mut result: Option<Vec<Domain>> = None;
        // when not None, domains[block:index] are all conditions with the same
        // field_expr
        let mut block: Option<usize> = None;

        let mut index = 0usize;
        loop {
            // enumerating domains and adding the sentinel as the stop item, so
            // that the last loop merges the domains and stops the iteration
            let (index_here, domain) =
                if index < domains.len() { (index, Some(&domains[index])) } else { (domains.len(), None) };
            let matching = match domain.and_then(domain_condition) {
                Some(condition) => operators.contains(&condition.operator.as_str()),
                None => false,
            };

            if let Some(block_index) = block {
                let same_field = match domain.and_then(domain_condition) {
                    Some(condition) => {
                        condition.field_expr
                            == domain_condition(&domains[block_index]).expect("block holds a condition").field_expr
                    }
                    None => false,
                };
                if !same_field {
                    // optimize domains[block:index] if necessary and "flush"
                    // them in result
                    let type_ok = if block_index < index_here.saturating_sub(1) {
                        match field_types {
                            None => true,
                            Some(types) => types
                                .contains(&condition_field_type(domain_condition(&domains[block_index]).expect("block holds a condition"), model)?),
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
                        result.as_mut().expect("set above").extend(optimization(cls, group, model)?);
                    } else if result.is_some() {
                        result.as_mut().expect("set above").extend(domains[block_index..index_here].iter().cloned());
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
}

// --------------------------------------------------
// Optimizations: conditions
// --------------------------------------------------

/// `a =? b  <=>  not b or a = b` (`_operator_equal_if_value`).
fn _operator_equal_if_value(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
    if !condition.value.is_truthy() {
        return Ok(Domain::true_());
    }
    Ok(condition_from(condition.field_expr.clone(), "=", condition.value.clone()))
}

/// Equality operators (`_operator_equal_as_in`): validation for some types
/// and translate collection into 'in'.
fn _operator_equal_as_in(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
    let value = &condition.value;
    let operator = if condition.operator == "=" { "in" } else { "not in" };
    let new_value = if value.is_collection() {
        let items = value.as_value_list();
        if items.is_empty() {
            // views sometimes use ('user_ids', '!=', []) to indicate the user is set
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
}

/// Make sure the value is an ordered set or use 'any' operator
/// (`_optimize_in_set`).
fn _optimize_in_set(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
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
}

/// Remove checks against a null value for required fields
/// (`_optimize_in_required`).
fn _optimize_in_required(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    let _value = condition.value.clone();
    // Python: field = condition._field(model) — falsy_value, required,
    // registry.not_null_fields, model._ids
    let _ = model;
    todo!("TODO(port): orm/domains.py:1394 needs FieldDef (falsy_value/required) and registry.not_null_fields (unit orm-core)")
}

/// Make sure the value is an optimized domain (or Query or SQL)
/// (`_optimize_any_domain`).
fn _optimize_any_domain(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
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
    Ok(condition_from(condition.field_expr.clone(), condition.operator.clone(), CondValue::Domain(Box::new(domain))))
}

/// `_optimize_any_domain_at_level`: optimize the sub-domain with the comodel
/// at the given level.
fn _optimize_any_domain_at_level(
    level: OptimizationLevel,
    condition: &DomainCondition,
    model: &ModelRef,
) -> OdooResult<Domain> {
    if condition_domain_value_is_domain(condition) {
        let _ = level;
        // Python: field = condition._field(model) — then comodel resolution
        // with model.env and the search_domain context
        let _ = model;
        todo!("TODO(port): orm/domains.py:1437 needs FieldDef and ModelRef.env (unit orm-core)")
    }
    Ok(Domain::Condition(condition.clone()))
}

fn condition_domain_value_is_domain(condition: &DomainCondition) -> bool {
    matches!(condition.value, CondValue::Domain(_))
}

fn _optimize_any_domain_at_basic(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    _optimize_any_domain_at_level(OptimizationLevel::Basic, condition, model)
}

fn _optimize_any_domain_at_dynamic(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    _optimize_any_domain_at_level(OptimizationLevel::DynamicValues, condition, model)
}

fn _optimize_any_domain_at_full(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    _optimize_any_domain_at_level(OptimizationLevel::Full, condition, model)
}

/// Validate value for pattern matching, must be a str (`_optimize_like_str`).
fn _optimize_like_str(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    let value = &condition.value;
    if !value.is_truthy() {
        // =like matches only empty string (inverse the condition)
        // Python reads the field first: relational and non-relation fields
        // behave differently
        let is_relational = super::condition::condition_orm::field_is_relational(condition, model)?;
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
}

/// Search relational using `display_name` (`_optimize_relational_name_search`):
/// when a relational field is compared to a string, we actually want to make
/// a condition on the `display_name` field. Negative conditions are
/// translated into a "not any" for consistency.
fn _optimize_relational_name_search(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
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
}

/// `b in boolean_values` (`_optimize_boolean_in`).
fn _optimize_boolean_in(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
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
        // when comparing boolean values, always compare to [True] if possible
        // it eases the implementation of search methods
        let new_operator = _INVERSE_OPERATOR[new_operator.as_str()];
        return Ok(condition_from(
            condition.field_expr.clone(),
            new_operator,
            CondValue::Set(OrderedSet::new([Value::Bool(true)])),
        ));
    }
    Ok(condition_from(condition.field_expr.clone(), new_operator, new_value))
}

/// `b in [True, False]  =>  True` (`_optimize_boolean_in_all`).
fn _optimize_boolean_in_all(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
    if condition.value.is_collection() {
        let items = condition.value.as_value_list();
        let only_bools = items.iter().all(|v| matches!(v, Value::Bool(_)));
        let has_false = items.iter().any(|v| !v.is_truthy());
        let has_true = items.iter().any(|v| v.is_truthy());
        // set(condition.value) == {False, True}: the tautology is simplified
        // to a boolean; note that this optimization removes fields (like
        // active) from the domain, so we do this only on FULL level to avoid
        // removing it from sub-domains
        if only_bools && has_false && has_true {
            return Ok(Domain::Bool(condition.operator == "in"));
        }
    }
    Ok(Domain::Condition(condition.clone()))
}

/// Transform expressions like `(field, 'not in', excl)` into
/// `(field, 'in', incl)` (`_optimize_type_selection`). This may lead to
/// better performance if `field` is indexed.
fn _optimize_type_selection(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    let _ = condition_field_type(condition, model)?;
    todo!("TODO(port): orm/domains.py:1788 needs FieldDef._selection (unit orm-core)")
}

/// Transform a hierarchy operator into a simpler domain
/// (`_operator_hierarchy`): needs the model environment to resolve the
/// hierarchy.
fn _operator_hierarchy(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    // Python: `if value is False: return FALSE`
    if matches!(condition.value.as_value(), Some(Value::Bool(false))) {
        return Ok(Domain::false_());
    }
    let _ = condition_field_type(condition, model)?;
    todo!("TODO(port): orm/domains.py:1829 needs FieldDef and ModelRef.env to resolve the hierarchy (unit orm-core)")
}

/// The `access` operator: the record rules of the comodel
/// (`_operator_access_rule_domain`).
fn _operator_access_rule_domain(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    let _ = condition_field_type(condition, model)?;
    todo!("TODO(port): orm/domains.py:1930 needs FieldDef and ModelRef._access_domain (unit orm-core)")
}

/// `any` / `not any` on a field with `bypass_search_access`, or as superuser:
/// use the internal `any!` operator (`_optimize_any_with_rights`).
fn _optimize_any_with_rights(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    let _ = condition_field_type(condition, model)?;
    todo!("TODO(port): orm/domains.py:1972 needs ModelRef.env.su and FieldDef.bypass_search_access (unit orm-core)")
}

/// Avoid comodel's subquery, if it can be compared with the field directly
/// (`_optimize_m2o_bypass_comodel_id_lookup`).
fn _optimize_m2o_bypass_comodel_id_lookup(condition: &DomainCondition, _model: &ModelRef) -> OdooResult<Domain> {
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
                        let Some(set) = set_of(&val) else { return Ok(Domain::Condition(condition.clone())) };
                        condition_from(condition.field_expr.clone(), "in", CondValue::Set(set.difference(&false_set)))
                    }
                    "not in" => {
                        let Some(set) = set_of(&val) else { return Ok(Domain::Condition(condition.clone())) };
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
/// the "any!" operator directly (`_optimize_x2m_in_operator`).
fn _optimize_x2m_in_operator(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    if !matches!(condition.operator.as_str(), "in" | "not in") {
        return Ok(Domain::Condition(condition.clone()));
    }
    let _field_expr = condition.field_expr.clone();
    let _ids = set_of(&condition.value);
    // Python: comodel = model.env[condition._field(model).comodel_name]
    let _ = model;
    todo!("TODO(port): orm/domains.py:2024 needs ModelRef.env and FieldDef.comodel_name (unit orm-core)")
}

/// Transform `(field, 'properties', ...)` date/datetime values at the
/// dynamic level (`_optimize_properties_date_datetime`).
fn _optimize_properties_date_datetime(condition: &DomainCondition, model: &ModelRef) -> OdooResult<Domain> {
    let _ = model;
    // Python: definition = model.get_property_definition(condition.field_expr)
    let _ = condition;
    todo!("TODO(port): orm/domains.py:1762 needs ModelRef.get_property_definition (unit orm-core)")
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
    debug_assert!(conditions.iter().all(|c| matches!(c.value, CondValue::Set(_))));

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
    model: &ModelRef,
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
    model: &ModelRef,
) -> OdooResult<Vec<Domain>> {
    if cls == NaryKind::And {
        return Ok(conditions.into_iter().map(Domain::Condition).collect());
    }
    let _ = condition_field_type(&conditions[0], model)?; // gate: x2many fields only
    Ok(_merge_set_conditions(cls, &conditions))
}

/// Merge domains of 'not in' conditions for x2many fields like for 'not any'
/// operator (`_optimize_merge_set_conditions_x2many_not_in`).
fn _merge_set_conditions_x2many_not_in(
    cls: NaryKind,
    conditions: Vec<DomainCondition>,
    model: &ModelRef,
) -> OdooResult<Vec<Domain>> {
    if cls == NaryKind::Or {
        return Ok(conditions.into_iter().map(Domain::Condition).collect());
    }
    let _ = condition_field_type(&conditions[0], model)?; // gate: x2many fields only
    Ok(_merge_set_conditions(cls, &conditions))
}

/// Merge domains of 'any' conditions for relational fields (`_merge_any`).
/// This will lead to a smaller number of sub-queries which are equivalent:
///
/// ```text
/// a any (f = 8) or a any (g = 5)  <=>  a any (f = 8 or g = 5)     (for all fields)
/// a any (f = 8) and a any (g = 5)  <=>  a any (f = 8 and g = 5)   (for many2one fields only)
/// ```
fn _merge_any(cls: NaryKind, conditions: Vec<DomainCondition>, model: &ModelRef) -> OdooResult<Vec<Domain>> {
    let field_type = condition_field_type(&conditions[0], model)?;
    if field_type != "many2one" && cls == NaryKind::And {
        return Ok(conditions.into_iter().map(Domain::Condition).collect());
    }
    _merge_any_not_any(conditions, |values| Domain::Nary(NaryDomain::new(cls, values)))
}

/// Merge domains of 'not any' conditions for relational fields
/// (`_merge_not_any`):
///
/// ```text
/// a not any (f = 1) or a not any (g = 5) => a not any (f = 1 and g = 5)   (for many2one fields only)
/// a not any (f = 1) and a not any (g = 5) => a not any (f = 1 or g = 5)   (for all fields)
/// ```
fn _merge_not_any(cls: NaryKind, conditions: Vec<DomainCondition>, model: &ModelRef) -> OdooResult<Vec<Domain>> {
    let field_type = condition_field_type(&conditions[0], model)?;
    if field_type != "many2one" && cls == NaryKind::Or {
        return Ok(conditions.into_iter().map(Domain::Condition).collect());
    }
    _merge_any_not_any(conditions, |values| {
        Domain::Nary(NaryDomain::new(cls.inverse(), values))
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
        return Ok(merge_conditions
            .into_iter()
            .chain(other_conditions)
            .map(|c| Domain::Condition(c))
            .collect());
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
    result.extend(other_conditions.into_iter().map(|c| Domain::Condition(c)));
    Ok(result)
}

/// Merge (adjacent) conditions that are the same (`_optimize_same_conditions`):
/// quick optimization for some conditions, just compare if we have the same
/// condition twice.
fn _optimize_same_conditions(_cls: NaryKind, conditions: &[Domain], _model: &ModelRef) -> OdooResult<Vec<Domain>> {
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
        let positive_op =
            NEGATIVE_CONDITION_OPERATORS.get(operator.as_str()).copied().unwrap_or(operator.as_str());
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

    use odoo_tools::sql::SQL;

    fn sql() -> SQL {
        SQL::new("x").unwrap()
    }

    fn cond(field: &str, operator: &str, value: impl Into<CondValue>) -> DomainCondition {
        DomainCondition::new(field, operator, value.into())
    }

    fn set(items: &[i64]) -> CondValue {
        CondValue::Set(OrderedSet::new(items.iter().map(|v| Value::Int(*v))))
    }

    fn as_condition(domain: &Domain) -> &DomainCondition {
        domain.as_condition().expect("expected a condition")
    }

    fn model() -> ModelRef {
        ModelRef
    }

    #[test]
    fn operator_equal_if_value() {
        // a =? False  <=>  True
        let condition = cond("a", "=?", CondValue::from_value(Value::Bool(false)));
        let domain = _operator_equal_if_value(&condition, &model()).unwrap();
        assert_eq!(domain, Domain::true_());
        // a =? 5  <=>  a = 5
        let condition = cond("a", "=?", CondValue::from_value(Value::Int(5)));
        let domain = _operator_equal_if_value(&condition, &model()).unwrap();
        assert_eq!(as_condition(&domain).operator, "=");
        assert_eq!(as_condition(&domain).value.as_value(), Some(&Value::Int(5)));
    }

    #[test]
    fn operator_equal_as_in() {
        let model = model();
        // ('a', '=', [1, 2]) → ('a', 'in', {1, 2}) (with the deprecation warning)
        let condition = cond("a", "=", CondValue::from_value(Value::from_vec([Value::Int(1), Value::Int(2)])));
        let domain = _operator_equal_as_in(&condition, &model).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2));
        // ('a', '!=', []) → ('a', 'not in', {False})
        let condition = cond("a", "!=", CondValue::from_value(Value::Array(vec![])));
        let domain = _operator_equal_as_in(&condition, &model).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "not in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.contains(&Value::Bool(false)) && s.len() == 1));
        // ('a', '=', SQL("x")) → ('a', 'in', SQL("(x)"))
        let condition = cond("a", "=", CondValue::Sql(sql()));
        let domain = _operator_equal_as_in(&condition, &model).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Sql(s) if s.sql_tuple().0 == "(x)"));
        // ('a', '=', 1) → ('a', 'in', {1})
        let condition = cond("a", "=", CondValue::from_value(Value::Int(1)));
        let domain = _operator_equal_as_in(&condition, &model).unwrap();
        assert!(matches!(&as_condition(&domain).value, CondValue::Set(s) if s.len() == 1));
    }

    #[test]
    fn optimize_in_set() {
        let model = model();
        // ('a', 'in', {1}) unchanged
        let condition = cond("a", "in", set(&[1]));
        assert_eq!(_optimize_in_set(&condition, &model).unwrap(), Domain::Condition(condition.clone()));
        // ('a', 'in', SQL) → ('a', 'any', SQL)
        let condition = cond("a", "in", CondValue::Sql(sql()));
        let domain = _optimize_in_set(&condition, &model).unwrap();
        assert_eq!(as_condition(&domain).operator, "any");
        // ('a', 'not in', SQL) → ('a', 'not any', SQL)
        let condition = cond("a", "not in", CondValue::Sql(sql()));
        let domain = _optimize_in_set(&condition, &model).unwrap();
        assert_eq!(as_condition(&domain).operator, "not any");
        // ('a', 'in', []) → False
        let condition = cond("a", "in", CondValue::Value(Value::Array(vec![])));
        assert_eq!(_optimize_in_set(&condition, &model).unwrap(), Domain::false_());
        // ('a', 'not in', []) → True
        let condition = cond("a", "not in", CondValue::Value(Value::Array(vec![])));
        assert_eq!(_optimize_in_set(&condition, &model).unwrap(), Domain::true_());
        // ('a', 'in', 1) → ('a', 'in', {1})
        let condition = cond("a", "in", CondValue::from_value(Value::Int(1)));
        let domain = _optimize_in_set(&condition, &model).unwrap();
        assert!(matches!(&as_condition(&domain).value, CondValue::Set(s) if s.len() == 1));
    }

    #[test]
    fn optimize_any_domain() {
        let model = model();
        // ('a', 'any', SQL) → ('a', 'any!', SQL)
        let condition = cond("a", "any", CondValue::Sql(sql()));
        let domain = _optimize_any_domain(&condition, &model).unwrap();
        assert_eq!(as_condition(&domain).operator, "any!");
        // ('a', 'not any', SQL) → ('a', 'not any!', SQL)
        let condition = cond("a", "not any", CondValue::Sql(sql()));
        let domain = _optimize_any_domain(&condition, &model).unwrap();
        assert_eq!(as_condition(&domain).operator, "not any!");
        // ('a', 'any!', SQL) unchanged
        let condition = cond("a", "any!", CondValue::Sql(sql()));
        assert_eq!(_optimize_any_domain(&condition, &model).unwrap(), Domain::Condition(condition.clone()));
        // NOTE: for raw (non ANY_TYPES) values Python reads the field right
        // after `Domain(value)` — the `id` special case and the re-creation
        // branch need the field (orm-core) and are behind the
        // condition_field_name todo.
    }

    #[test]
    fn like_str_validation() {
        let model = model();
        // ('a', 'like', 'abc') unchanged
        let condition = cond("a", "like", CondValue::from_value(Value::from("abc")));
        assert_eq!(_optimize_like_str(&condition, &model).unwrap(), Domain::Condition(condition.clone()));
        // ('a', 'ilike', 3) → ('a', 'ilike', '3')
        let condition = cond("a", "ilike", CondValue::from_value(Value::Int(3)));
        let domain = _optimize_like_str(&condition, &model).unwrap();
        assert_eq!(as_condition(&domain).value.as_value(), Some(&Value::from("3")));
        // ('a', '=like', 3) → TypeError
        let condition = cond("a", "=like", CondValue::from_value(Value::Int(3)));
        assert!(_optimize_like_str(&condition, &model).is_err());
        // ('a', 'like', SQL) → TypeError
        let condition = cond("a", "like", CondValue::Sql(sql()));
        assert!(_optimize_like_str(&condition, &model).is_err());
    }

    #[test]
    fn boolean_in() {
        let model = model();
        // ('b', 'in', [True]) unchanged
        let condition = cond(
            "b",
            "in",
            CondValue::from_value(Value::from_vec([Value::Bool(true)])),
        );
        assert_eq!(_optimize_boolean_in(&condition, &model).unwrap(), Domain::Condition(condition.clone()));
        // ('b', 'in', [False]) → ('b', 'not in', [True])
        let condition = cond(
            "b",
            "in",
            CondValue::from_value(Value::from_vec([Value::Bool(false)])),
        );
        let domain = _optimize_boolean_in(&condition, &model).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "not in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.contains(&Value::Bool(true))));
        // ('b', 'not in', [False]) → ('b', 'in', [True])
        let condition = cond(
            "b",
            "not in",
            CondValue::from_value(Value::from_vec([Value::Bool(false)])),
        );
        let domain = _optimize_boolean_in(&condition, &model).unwrap();
        assert_eq!(as_condition(&domain).operator, "in");
        // parse non-bool values: ('b', 'in', ['t', 'f']) → {True, False}
        let condition = cond(
            "b",
            "in",
            CondValue::from_value(Value::from_vec([Value::from("t"), Value::from("f")])),
        );
        let domain = _optimize_boolean_in(&condition, &model).unwrap();
        assert!(matches!(&as_condition(&domain).value, CondValue::Set(s) if s.len() == 2));
        // not a collection: raise
        let condition = cond("b", "=", CondValue::from_value(Value::Bool(true)));
        assert!(_optimize_boolean_in(&condition, &model).is_err());
    }

    #[test]
    fn boolean_in_all() {
        let model = model();
        // b in [True, False] => True
        let condition = cond(
            "b",
            "in",
            CondValue::from_value(Value::from_vec([Value::Bool(true), Value::Bool(false)])),
        );
        assert_eq!(_optimize_boolean_in_all(&condition, &model).unwrap(), Domain::true_());
        // b not in [True, False] => False
        let condition = cond(
            "b",
            "not in",
            CondValue::from_value(Value::from_vec([Value::Bool(true), Value::Bool(false)])),
        );
        assert_eq!(_optimize_boolean_in_all(&condition, &model).unwrap(), Domain::false_());
        // b in [True] unchanged
        let condition = cond(
            "b",
            "in",
            CondValue::from_value(Value::from_vec([Value::Bool(true)])),
        );
        assert_eq!(_optimize_boolean_in_all(&condition, &model).unwrap(), Domain::Condition(condition.clone()));
    }

    #[test]
    fn m2o_bypass_comodel_id_lookup() {
        let model = model();
        // a ANY! (id IN {1, 2})  =>  a IN {1, 2}
        let condition = cond(
            "a",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond("id", "in", set(&[1, 2]))))),
        );
        let domain = _optimize_m2o_bypass_comodel_id_lookup(&condition, &model).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2));
        // a NOT ANY! (id IN {1, 2})  =>  ~a IN {1, 2}  =  a NOT IN {1, 2}
        let condition = cond(
            "a",
            "not any!",
            CondValue::Domain(Box::new(Domain::Condition(cond("id", "in", set(&[1, 2]))))),
        );
        let domain = _optimize_m2o_bypass_comodel_id_lookup(&condition, &model).unwrap();
        assert!(domain.as_not().is_some() || as_condition(&domain).operator == "not in");
        // a ANY! (id NOT IN {1})  =>  a NOT IN {1, False}
        let condition = cond(
            "a",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond("id", "not in", set(&[1]))))),
        );
        let domain = _optimize_m2o_bypass_comodel_id_lookup(&condition, &model).unwrap();
        let c = as_condition(&domain);
        assert_eq!(c.operator, "not in");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2 && s.contains(&Value::Bool(false))));
        // a ANY! (id ANY! X)  =>  a ANY! X
        let condition = cond(
            "a",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond(
                "id",
                "any!",
                CondValue::Domain(Box::new(cond("x", "=", CondValue::from_value(Value::Int(1))).into())),
            )))),
        );
        let domain = _optimize_m2o_bypass_comodel_id_lookup(&condition, &model).unwrap();
        assert_eq!(as_condition(&domain).operator, "any!");
        // a ANY! (id NOT ANY! X)  =>  a != False AND a NOT ANY! X
        let condition = cond(
            "a",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond(
                "id",
                "not any!",
                CondValue::Domain(Box::new(cond("x", "=", CondValue::from_value(Value::Int(1))).into())),
            )))),
        );
        let domain = _optimize_m2o_bypass_comodel_id_lookup(&condition, &model).unwrap();
        let nary = domain.as_nary().expect("an AND of two conditions");
        assert_eq!(nary.kind, NaryKind::And);
        assert_eq!(nary.children.len(), 2);
        // non-id sub-conditions unchanged
        let condition = cond(
            "a",
            "any!",
            CondValue::Domain(Box::new(Domain::Condition(cond("x", "in", set(&[1]))))),
        );
        assert_eq!(
            _optimize_m2o_bypass_comodel_id_lookup(&condition, &model).unwrap(),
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
        assert!(matches!(&c.value, CondValue::Set(s) if s.contains(&Value::Int(2)) && s.contains(&Value::Int(5)) && !s.contains(&Value::Int(1))));
    }

    #[test]
    fn nary_condition_optimization_adapter() {
        let model = model();
        // groups the adjacent same-field 'in' conditions of an OR and merges them
        let domains = vec![
            Domain::Condition(cond("a", "in", set(&[1]))),
            Domain::Condition(cond("b", "in", set(&[9]))),
            Domain::Condition(cond("a", "in", set(&[2]))),
        ];
        // note: the adapter only merges ADJACENT same-field conditions
        let domains = vec![
            domains[0].clone(),
            domains[2].clone(),
            domains[1].clone(),
        ];
        let merge = nary_condition_optimization(&["in", "not in"], None, _merge_set_conditions_mono_value_gate_free);
        let result = merge(NaryKind::Or, &domains, &model).unwrap();
        assert_eq!(result.len(), 2);
        let c = result[0].as_condition().unwrap();
        assert_eq!(c.field_expr, "a");
        assert!(matches!(&c.value, CondValue::Set(s) if s.len() == 2));
        // a single condition per field: unchanged
        let single = vec![domains[0].clone()];
        let result = merge(NaryKind::Or, &single, &model).unwrap();
        assert_eq!(result.len(), 1);
    }

    /// A stand-in merge body that skips the field-type gate of
    /// `_merge_set_conditions_mono_value` (which needs the field).
    fn _merge_set_conditions_mono_value_gate_free(
        cls: NaryKind,
        conditions: Vec<DomainCondition>,
        _model: &ModelRef,
    ) -> OdooResult<Vec<Domain>> {
        Ok(_merge_set_conditions(cls, &conditions))
    }

    #[test]
    fn same_conditions_merge() {
        let model = model();
        let conditions = vec![
            Domain::Condition(cond("a", "=", CondValue::from_value(Value::Int(1)))),
            Domain::Condition(cond("a", "=", CondValue::from_value(Value::Int(1)))),
            Domain::Condition(cond("b", "=", CondValue::from_value(Value::Int(2)))),
        ];
        let result = _optimize_same_conditions(NaryKind::And, &conditions, &model).unwrap();
        assert_eq!(result.len(), 2);
        // no duplicates: same list
        let conditions = vec![
            Domain::Condition(cond("a", "=", CondValue::from_value(Value::Int(1)))),
            Domain::Condition(cond("b", "=", CondValue::from_value(Value::Int(2)))),
        ];
        let result = _optimize_same_conditions(NaryKind::And, &conditions, &model).unwrap();
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn nary_sort_key() {
        let mut domains = vec![
            Domain::Condition(cond("b", "like", CondValue::from_value(Value::from("x")))),
            Domain::Condition(cond("a", "in", set(&[1]))),
            Domain::not_of(Domain::true_()),
            Domain::Condition(cond("a", "any", CondValue::Domain(Box::new(cond("x", "=", CondValue::from_value(Value::Int(1))).into())))),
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
            assert!(!registered_optimizations(level, "=").is_empty() || level != OptimizationLevel::Basic);
            assert!(!registered_optimizations(level, "any").is_empty());
        }
        assert!(!registered_optimizations(OptimizationLevel::Basic, "boolean").is_empty());
        assert!(!registered_optimizations(OptimizationLevel::Full, "many2one").is_empty());
    }
}

