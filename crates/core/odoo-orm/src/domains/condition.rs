//! The condition-specific methods of `odoo/orm/domains.py` (unit:
//! orm-domain): `DomainCondition._optimize_step`, `__get_field` / `_field`,
//! `_optimize_field_search_method`, `_as_predicate` and `_to_sql`.
//!
//! The field-dependent steps go through the search/access/fields units:
//! `Records::check_field_access` (orm-access), `Records::_search`
//! (orm-search), `FieldDef::condition_to_sql` / `filter_function`
//! (`models_search::field_sql`).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_tools::sql::SQL;

use super::domain::{condition_from, is_same_object, Domain, DomainCondition, DomainPredicate};
use super::operators::{OptimizationLevel, STANDARD_CONDITION_OPERATORS};
use super::optimize::{registered_optimizations, _optimize_boolean_in_all};
use super::value::CondValue;
use crate::fields::{BoxedFieldFuture, FieldArgs, FieldDef, FieldType, MethodSpec};
use crate::method::Ret;
use crate::query::TableSQL;
use crate::records::Records;

impl DomainCondition {
    /// `__get_field`: get the field of the expression, or raise an exception.
    /// Returns the field and the property name (`parse_field_expr`).
    pub(crate) fn get_field<'a>(&'a self, model: &'a Records) -> OdooResult<(&'a FieldDef, String)> {
        let (field_name, property_name) = crate::utils::parse_field_expr(&self.field_expr)
            .ok_or_else(|| OdooError::internal(format!("Invalid field expression {:?}", self.field_expr)))?;
        let field = model
            .class()
            .field(&field_name)
            .ok_or_else(|| self._raise(&format!("Invalid field {}.{}", model.model_name(), field_name)))?;
        Ok((field, property_name.unwrap_or_default()))
    }

    /// `_field`: the Field instance for the expression (Python caches it on
    /// the condition; the port re-resolves — the class fields are immutable).
    pub(crate) fn field<'a>(&'a self, model: &'a Records) -> OdooResult<&'a FieldDef> {
        Ok(self.get_field(model)?.0)
    }

    /// `_optimize_step`: optimization step.
    ///
    /// Apply some generic optimizations and then dispatch optimizations
    /// according to the operator and the type of the field.
    ///
    /// - Validate the field.
    /// - Decompose *paths* into domains using 'any'.
    /// - If the field is *not stored*, run the search function of the field.
    /// - Run optimizations.
    /// - Check the output.
    pub(crate) fn optimize_step<'a>(
        &'a self,
        model: &'a Records,
        level: OptimizationLevel,
    ) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(async move {
            debug_assert!(
                level == self.opt_level.next_level(),
                "Trying to skip optimization level after {}",
                self.opt_level.name()
            );

            let field: &FieldDef;
            if level == OptimizationLevel::Basic {
                // optimize path
                let (resolved, property_name) = self.get_field(model)?;
                if !property_name.is_empty() && resolved.ty.is_relational() {
                    let sub_domain = Domain::Condition(DomainCondition::new(
                        property_name,
                        self.operator.clone(),
                        self.value.clone(),
                    ));
                    return Ok(condition_from(
                        resolved.name.clone(),
                        "any",
                        CondValue::Domain(Box::new(sub_domain)),
                    ));
                }
                field = resolved;
            } else {
                field = self.field(model)?;
            }

            if level == OptimizationLevel::Full {
                // resolve inherited fields
                // inherits implies both Field.delegate=True and
                // Field.bypass_search_access=True, so no additional permission
                // is added by the 'any' operator below
                if field.inherited {
                    let related = field.related.as_deref().expect("inherited fields have a related");
                    let parent_fname = related.split('.').next().unwrap_or_default();
                    let parent_domain = DomainCondition::new(
                        self.field_expr.clone(),
                        self.operator.clone(),
                        self.value.clone(),
                    );
                    return Ok(condition_from(
                        parent_fname,
                        "any",
                        CondValue::Domain(Box::new(Domain::Condition(parent_domain))),
                    ));
                }

                // handle searchable fields
                if field.search.is_some() && field.name == self.field_expr {
                    if field.ty == FieldType::Boolean {
                        // apply the tautology before trying the search method;
                        // this is a basic optimization, but for the active
                        // flag it is left for later
                        let domain = _optimize_boolean_in_all(self, model).await?;
                        if matches!(domain, Domain::Bool(_)) {
                            return Ok(domain);
                        }
                    }
                    let domain = self.optimize_field_search_method(model).await?;
                    // The domain is optimized so that value data types are
                    // comparable. Only simple optimization to avoid endless
                    // recursion.
                    let domain = domain.optimize(model).await?;
                    // Python: `if domain != self` (see the loop below)
                    if !is_same_object(&domain, &Domain::Condition(self.clone())) {
                        return Ok(domain);
                    }
                }

                if field.store != Some(true) && !field_has_sql(field) {
                    return Err(self._raise("Field has no SQL representation because it is not stored"));
                }
            }

            // apply optimizations of the level for operator and type
            // (Python: `if domain != self: return domain` — with the identity
            // semantics of in-place mutation: a structurally equal domain
            // whose sub-domains were leveled up is a new, more optimized
            // object here, see `is_same_object`)
            for opt in registered_optimizations(level, self.operator.as_str()) {
                let domain = opt(self, model).await?;
                if !is_same_object(&domain, &Domain::Condition(self.clone())) {
                    return Ok(domain);
                }
            }
            for opt in registered_optimizations(level, field.ty.python_name()) {
                let domain = opt(self, model).await?;
                if !is_same_object(&domain, &Domain::Condition(self.clone())) {
                    return Ok(domain);
                }
            }

            // final checks
            if !STANDARD_CONDITION_OPERATORS.contains(self.operator.as_str())
                && level == OptimizationLevel::Full
            {
                return Err(self._raise("Not standard operator left"));
            }

            Ok(Domain::Condition(self.clone()))
        })
    }

    /// The domain value of the condition, when its value is a domain.
    pub(in crate::domains) fn domain_value(&self) -> Option<&Domain> {
        match &self.value {
            CondValue::Domain(domain) => Some(domain),
            _ => None,
        }
    }

    /// Whether any condition of the sub-domain holds a plain value (Python:
    /// `any(not isinstance(cond.value, (SQL, Query)) for cond in
    /// value.iter_conditions())`).
    fn sub_domain_has_plain_values(domain: &Domain) -> bool {
        domain
            .iter_conditions()
            .iter()
            .any(|condition| !matches!(condition.value, CondValue::Sql(_) | CondValue::Query(_)))
    }

    /// `Field.determine_domain(model, operator, value)`: run the field's
    /// `search` method. `Ok(None)` is Python's `NotImplementedError` (the
    /// field has no search method).
    async fn determine_domain(
        field: &FieldDef,
        model: &Records,
        operator: &str,
        value: &CondValue,
    ) -> OdooResult<Option<Domain>> {
        let Some(MethodSpec::Name(name)) = field.search.as_ref() else {
            // Python: raise NotImplementedError — no search method
            return Ok(None);
        };
        let value = value.to_legacy();
        let ret = model.call(name, &[Value::from(operator), value], &Object::new()).await?;
        match ret {
            Ret::None => Err(OdooError::internal(format!(
                "search method {name} returned None"
            ))),
            Ret::Value(v) => Ok(Some(Domain::new_internal(&v)?)),
            Ret::Records(recs) => {
                // a recordset result: the domain list form of its ids
                let ids: Vec<Value> = recs.ids().iter().map(|id| id.to_value()).collect();
                let leaf = Value::from_vec([Value::from("id"), Value::from("in"), Value::from_vec(ids)]);
                Ok(Some(Domain::new_internal(&Value::from_vec([leaf]))?))
            }
        }
    }

    /// `_optimize_field_search_method`: use the `Field.search` function of
    /// the field (access checks, comodel searches for `any` domains, the
    /// `determine_domain` fallbacks and the `'='`/`'!='`/`'any!'`
    /// compatibility paths).
    pub(crate) fn optimize_field_search_method<'a>(
        &'a self,
        model: &'a Records,
    ) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(async move {
            let field = self.field(model)?;
            let operator = self.operator.clone();
            // Python rebinds `model = model.sudo()` on the compute_sudo path
            // (unreachable until orm-access lands, hence the allow)
            #[allow(unused_mut)]
            let mut model = model.clone();
            let mut original_error: Option<OdooError> = None;

            if !model.env().su() {
                if !matches!(operator.as_str(), "any!" | "not any!") {
                    // Python: model.check_field_access(field, 'read')
                    model.check_field_access(field, "read").await?;
                }
                if field.compute_sudo == Some(true) {
                    // run search in sudo because the compute is done in sudo as well
                    model = model.sudo(true);
                }
            }

            // Python rebinds `value = DomainCondition('id', 'any!', query)`
            // on the any-branch
            let mut value = self.value.clone();
            if matches!(operator.as_str(), "any" | "not any" | "any!" | "not any!")
                && field.ty.is_relational()
                && self.domain_value().is_some()
                && field.related.is_none() // related fields handle 'any' properly
                && Self::sub_domain_has_plain_values(self.domain_value().expect("checked above"))
            {
                // accept domains which are not context-dependent
                let comodel_name = field
                    .comodel()
                    .ok_or_else(|| self._raise("Cannot determine the comodel relation"))?;
                let mut comodel = model.env().try_model(comodel_name)?;
                // Python: comodel = comodel.with_context(**field.context) for
                // x2many fields, with_context(active_test=False) otherwise;
                // then query = comodel._search(value, bypass_access=bypass)
                if matches!(field.ty, FieldType::Many2many | FieldType::One2many) {
                    comodel = comodel.with_context(field_context(field));
                } else {
                    comodel = comodel.with_context(vals! {"active_test": false});
                }
                let bypass_access = operator.contains('!') || field_bypass_search_access(field);
                let query = comodel
                    ._search(
                        self.domain_value().expect("checked above"),
                        0,
                        None,
                        None,
                        true,
                        bypass_access,
                    )
                    .await?;
                value = CondValue::Query(query);
            }

            // use the `Field.search` function
            match Self::determine_domain(field, &model, &operator, &value).await {
                Ok(Some(domain)) => return Ok(domain), // Domain(computed_domain, internal=True)
                Ok(None) => {}
                Err(err) => original_error = Some(err),
            }
            // try with the positive operator
            if original_error.is_none() {
                if let Some(inversed_operator) = inverse_operator(&operator) {
                    match Self::determine_domain(field, &model, inversed_operator, &value).await {
                        Ok(Some(domain)) => return Ok(Domain::not_of(domain)),
                        Ok(None) | Err(_) => {}
                    }
                }
            }
            // compatibility for 'any!'
            if matches!(operator.as_str(), "any!" | "not any!") {
                // Python skips the attempt when the original exception was an
                // AccessError; the port keeps the attempt for user errors
                let attempt = match &original_error {
                    Some(err) => !(err.is_user_error() && !matches!(err, OdooError::AccessError(_))),
                    None => true,
                };
                if attempt {
                    let positive = DomainCondition::new(
                        self.field_expr.clone(),
                        operator.trim_end_matches('!').to_string(),
                        value.clone(),
                    );
                    match positive.optimize_field_search_method(&model.sudo(true)).await {
                        Ok(domain) => {
                            // Not strictly equivalent! If a search is
                            // executed, it will be done using sudo.
                            log::warn!("Field {} should implement 'any!' operator", field.display_name());
                            return Ok(domain);
                        }
                        Err(err) => {
                            if original_error.is_none() {
                                original_error = Some(err);
                            }
                        }
                    }
                }
            }
            // compatibility for '=' and '!='
            if matches!(operator.as_str(), "in" | "not in") {
                let items = value.as_value_list();
                let mut terms = Vec::with_capacity(items.len());
                let mut failed: Option<OdooError> = None;
                for item in &items {
                    let attempt_operator = if operator == "in" { "=" } else { "!=" };
                    let attempt =
                        Self::determine_domain(field, &model, attempt_operator, &CondValue::from_value(item.clone()))
                            .await;
                    match attempt {
                        Ok(Some(domain)) => terms.push(domain),
                        Ok(None) => {
                            break;
                        }
                        Err(err) => {
                            failed = failed.or(Some(err));
                            break;
                        }
                    }
                }
                if failed.is_none() {
                    return Ok(if operator == "in" { Domain::or_all(terms) } else { Domain::and_all(terms) });
                }
                if original_error.is_none() {
                    original_error = failed;
                }
            }
            // raise the error
            if let Some(err) = original_error {
                if err.is_user_error() {
                    return Err(err);
                }
            }
            let field_label = field.string.clone().unwrap_or_else(|| field.name.clone());
            // Python: model.env['ir.model']._get(model._name).name — the
            // composed class description is its stand-in
            let model_label = format!("{:?} ({})", model.class().description(), model.model_name());
            Err(OdooError::user(format!(
                "Unsupported operator on {field_label} {model_label} in {self:?}"
            )))
        })
    }

    /// `_as_predicate`: return a predicate function from the domain (bound to
    /// records). The predicate returns whether its argument (a single record)
    /// satisfies the domain. This is used to implement
    /// `Model.filtered_domain`.
    pub(crate) fn as_predicate<'a>(
        &'a self,
        records: &'a Records,
    ) -> BoxedFieldFuture<'a, DomainPredicate> {
        Box::pin(async move {
            if records.is_empty() {
                return Ok(falsy_predicate());
            }

            if self.opt_level < OptimizationLevel::DynamicValues {
                let optimized = Domain::Condition(self.clone())
                    ._optimize(records, OptimizationLevel::DynamicValues)
                    .await?;
                return optimized.as_predicate(records).await;
            }

            let operator = self.operator.clone();
            if matches!(operator.as_str(), "child_of" | "parent_of") {
                // TODO have a specific implementation for these
                let optimized = Domain::Condition(self.clone())
                    ._optimize(records, OptimizationLevel::Full)
                    .await?;
                return optimized.as_predicate(records).await;
            }

            debug_assert!(
                STANDARD_CONDITION_OPERATORS.contains(operator.as_str()),
                "Expecting a sub-set of operators"
            );
            let mut operator = operator;
            let mut field_expr = self.field_expr.clone();
            let mut value = self.value.clone();
            let mut positive_operator = super::operators::NEGATIVE_CONDITION_OPERATORS
                .get(operator.as_str())
                .copied()
                .unwrap_or(operator.as_str())
                .to_string();

            if matches!(value, CondValue::Sql(_)) {
                // transform into a Query value: similar to a search with
                // [('id', 'in', records.ids), *condition]
                let (condition, any_operator) = if positive_operator == operator {
                    (Domain::Condition(self.clone()), "any!".to_string())
                } else {
                    (Domain::not_of(Domain::Condition(self.clone())), "not any!".to_string())
                };
                operator = any_operator.clone();
                positive_operator = "any!".to_string();
                field_expr = "id".to_string();
                // Python: records._filtered_access('read')._as_query(ordered=False)
                let accessible = records.filtered_access("read").await?;
                let query = accessible._as_query(false)?;
                let search_domain = Domain::condition("id", "any!", CondValue::Query(query.clone()));
                let optimized = condition.optimize_full(records, Some(search_domain)).await?;
                query.add_where(optimized.to_sql(&query.table()).await?)?;
                value = CondValue::Query(query);
            }

            if matches!(value, CondValue::Query(_)) {
                // rebuild a domain with an 'in' values
                if !matches!(positive_operator.as_str(), "in" | "any" | "any!") {
                    return Err(self._raise("Cannot filter using Query without the 'any' or 'in' operator"));
                }
                let query = match &value {
                    CondValue::Query(query) => query.clone(),
                    _ => unreachable!(),
                };
                let ids: Vec<Value> = query
                    .get_result_ids()
                    .await?
                    .into_iter()
                    .map(Value::Int)
                    .collect();
                let new_operator = if positive_operator != operator {
                    "not in".to_string()
                } else {
                    "in".to_string()
                };
                let condition = DomainCondition::new(
                    field_expr,
                    new_operator,
                    CondValue::Set(super::value::OrderedSet::new(ids)),
                );
                return condition.as_predicate(records).await;
            }

            let field = self.field(records)?;
            if field_expr == "display_name" {
                // when searching by name, ignore AccessError
                field_expr = "display_name.no_error".to_string();
            } else if field_expr == "id" {
                // for new records, compare to their origin
                field_expr = "id.origin".to_string();
            }

            // Python: func = field.filter_function(records, field_expr,
            //             positive_operator, value); return func, or its
            // negation for the negative operators
            let func = crate::models_search::filter_function(field, records, &field_expr, &positive_operator, &value).await?;
            if positive_operator == operator {
                Ok(func)
            } else {
                Ok(Arc::new(move |record: &Records| {
                    let func = Arc::clone(&func);
                    Box::pin(async move { func(record).await.map(|keep| !keep) })
                }))
            }
        })
    }

    /// `_to_sql`: build the SQL of the condition. The domain should be
    /// optimized first. `async` in the port: the access check and the
    /// per-type `condition_to_sql` are `async` (the relational conditions add
    /// joins to the query).
    pub(crate) async fn to_sql(&self, table: &TableSQL) -> OdooResult<SQL> {
        let field_expr = &self.field_expr;
        let operator = self.operator.as_str();
        if !STANDARD_CONDITION_OPERATORS.contains(operator) {
            return Err(OdooError::internal(format!(
                "Invalid operator {operator:?} for SQL in domain term ({:?}, {:?}, {:?})",
                field_expr,
                operator,
                self.value
            )));
        }
        if self.opt_level < OptimizationLevel::Full {
            return Err(OdooError::internal(format!(
                "Must fully optimize before generating the query ({:?}, {:?}, {:?})",
                field_expr, operator, self.value
            )));
        }

        let Some(model) = table.model() else {
            return Err(OdooError::internal(format!(
                "condition {self:?} needs a model to produce SQL"
            )));
        };
        let field = self.field(model)?;
        // Python: model.check_field_access(field, 'read') then
        // field.condition_to_sql(table, field_expr, operator, value)
        if !model.env().su() {
            model.check_field_access(field, "read").await?;
        }
        crate::models_search::condition_to_sql(field, table, field_expr, operator, &self.value).await
    }
}

/// The always-false predicate.
fn falsy_predicate() -> DomainPredicate {
    Arc::new(|_record| Box::pin(async { Ok(false) }))
}

/// `_INVERSE_OPERATOR.get(operator)`.
fn inverse_operator(operator: &str) -> Option<&'static str> {
    super::operators::_INVERSE_OPERATOR.get(operator).copied()
}

/// `field.falsy_value`: Python `None` on the base `Field`, `False` on
/// Boolean, `0` on the integer family, `0.0` on the float family and `''` on
/// the string family; `None` on everything else (the null-comparison rewrite
/// of `_negate` applies to those).
pub(in crate::domains) fn field_falsy_is_none(field: &FieldDef) -> bool {
    match field.ty {
        FieldType::Boolean
        | FieldType::Id
        | FieldType::Integer
        | FieldType::Many2oneReference
        | FieldType::Float
        | FieldType::Monetary
        | FieldType::Char
        | FieldType::Text
        | FieldType::Html => false,
        _ => true,
    }
}

/// `field.relational`.
pub(in crate::domains) fn field_is_relational(field: &FieldDef) -> bool {
    field.ty.is_relational()
}

/// `field.compute_sql` (fields.py:299, 689): set by the explicit
/// `compute_sql=` parameter, and automatically on related fields that are
/// not stored (`fields.py::_compute_sql_related`).
pub(in crate::domains) fn field_has_sql(field: &FieldDef) -> bool {
    field.compute_sql.is_some() || field.related.is_some()
}

/// `field.context` of a relational field (`{}` by default).
pub(in crate::domains) fn field_context(field: &FieldDef) -> Object {
    match &field.args {
        FieldArgs::Many2one { context, .. }
        | FieldArgs::One2many { context, .. }
        | FieldArgs::Many2many { context, .. } => context.clone().unwrap_or_default(),
        _ => Object::new(),
    }
}

/// `field.bypass_search_access` (`False` by default).
pub(in crate::domains) fn field_bypass_search_access(field: &FieldDef) -> bool {
    match &field.args {
        FieldArgs::Many2one { bypass_search_access, .. }
        | FieldArgs::One2many { bypass_search_access, .. }
        | FieldArgs::Many2many { bypass_search_access, .. } => {
            bypass_search_access.as_ref().copied().unwrap_or(false)
        }
        _ => false,
    }
}
