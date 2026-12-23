//! The `Domain` AST of `odoo/orm/domains.py` (unit: orm-domain): the node
//! types (`DomainBool`, `DomainNot`, `DomainAnd`/`DomainOr`, `DomainCustom`,
//! `DomainCondition`) as one enum, and the construction / combination /
//! iteration methods. The optimization machinery lives in `optimize.rs`, the
//! condition-specific methods in `condition.rs`.

use std::fmt;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_tools::sql::{SqlArg, SQL};

use super::operators::{
    is_false_leaf, is_true_leaf, CONDITION_OPERATORS, INTERNAL_CONDITION_OPERATORS, NEGATIVE_CONDITION_OPERATORS,
    _INVERSE_OPERATOR, MAX_OPTIMIZE_ITERATIONS, OptimizationLevel,
};
use super::value::{CondValue, OrderedSet};
use crate::fields::BoxedFieldFuture;
use crate::query::{Query, TableSQL};
use crate::records::Records;

/// The type of the `to_sql` closure of a [`DomainCustom`]
/// (`Callable[[TableSQL], SQL]`).
pub type CustomSql = Arc<dyn for<'a> Fn(&'a TableSQL) -> BoxedFieldFuture<'a, SQL> + Send + Sync>;

/// The type of the `predicate` closure of a [`DomainCustom`]
/// (`Callable[[BaseModel], bool]` — takes a single record).
pub type CustomPredicate = Arc<dyn for<'a> Fn(&'a Records) -> BoxedFieldFuture<'a, bool> + Send + Sync>;

/// The type of the `optimize` closure of a [`DomainCustom`]
/// (`Callable[[DomainCustom, BaseModel], Domain]`).
pub type CustomOptimize = Arc<dyn for<'a> Fn(&'a DomainCustom, &'a Records) -> BoxedFieldFuture<'a, Domain> + Send + Sync>;

/// A predicate on one record (`Callable[[BaseModel], bool]`), the result of
/// [`Domain::as_predicate`]. Evaluations are async: reading a field may hit
/// the database (prefetch), like every field access of the port.
pub type DomainPredicate = Arc<dyn for<'a> Fn(&'a Records) -> BoxedFieldFuture<'a, bool> + Send + Sync>;

/// Domain condition on field: `(field, operator, value)`
/// (`DomainCondition`). A field (or expression) is compared to a value; the
/// list of supported operators is [`CONDITION_OPERATORS`].
#[derive(Clone, Debug)]
pub struct DomainCondition {
    /// Field name or field path (`field_expr`).
    pub(crate) field_expr: String,
    /// A valid operator (`operator`).
    pub(crate) operator: String,
    /// A value for the comparison (`value`).
    pub(crate) value: CondValue,
    /// The optimization level (`_opt_level`; Python caches the resolved
    /// `Field` instance on the condition — dropped, the port re-resolves).
    pub(crate) opt_level: OptimizationLevel,
}

/// Domain condition that generates directly SQL and possibly a `filtered`
/// predicate (`DomainCustom`).
#[derive(Clone)]
pub struct DomainCustom {
    /// `to_sql(table)` (`self._sql`).
    pub(crate) sql: Option<CustomSql>,
    /// `predicate(record)` (`self._filtered`).
    pub(crate) filtered: Option<CustomPredicate>,
    /// `optimize_func(custom_domain, model)` (`self._optimize_func`).
    pub(crate) optimize_func: Option<CustomOptimize>,
    /// `_opt_level`: FULL without an optimize function, DYNAMIC_VALUES with.
    pub(crate) opt_level: OptimizationLevel,
}

/// AND / OR (Python classes `DomainAnd` / `DomainOr`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NaryKind {
    And,
    Or,
}

impl NaryKind {
    /// The polish-notation operator (`OPERATOR`).
    pub fn operator(self) -> &'static str {
        match self {
            NaryKind::And => "&",
            NaryKind::Or => "|",
        }
    }

    /// The SQL operator (`OPERATOR_SQL`).
    pub fn operator_sql(self) -> OdooResult<SQL> {
        match self {
            NaryKind::And => SQL::new(" AND "),
            NaryKind::Or => SQL::new(" OR "),
        }
    }

    /// The neutral element (`ZERO`): TRUE for AND, FALSE for OR.
    pub fn zero(self) -> Domain {
        match self {
            NaryKind::And => Domain::true_(),
            NaryKind::Or => Domain::false_(),
        }
    }

    /// The inverted nary type (`INVERSE`).
    pub fn inverse(self) -> NaryKind {
        match self {
            NaryKind::And => NaryKind::Or,
            NaryKind::Or => NaryKind::And,
        }
    }
}

/// Negation domain, contains a single child (`DomainNot`).
#[derive(Clone)]
pub struct NotDomain {
    /// The negated domain (`child`).
    pub(crate) child: Box<Domain>,
    /// The optimization level (`_opt_level`).
    pub(crate) opt_level: OptimizationLevel,
}

/// An AND / OR node (`DomainNary`): kind + at least 2 children.
#[derive(Clone)]
pub struct NaryDomain {
    /// The operator (`type(self)`).
    pub(crate) kind: NaryKind,
    /// The children (`children`).
    pub(crate) children: Vec<Domain>,
    /// The optimization level (`_opt_level`).
    pub(crate) opt_level: OptimizationLevel,
}

/// Representation of a domain as an AST (`Domain`). The Python class
/// hierarchy is one enum here; the subclasses' methods are the enum methods.
///
/// The domain represents a first-order logical expression: n-ary operators
/// (AND, OR), the unary NOT, the boolean constants TRUE / FALSE, custom
/// (model-provided) domains, and simple conditions `(expression, operator,
/// value)`.
///
/// Domains are not hashable in Python (`__hash__` raises); the port has no
/// `Hash` implementation for the same reason.
#[derive(Clone)]
pub enum Domain {
    /// `DomainBool`: constant domain, TRUE / FALSE.
    Bool(bool),
    /// `DomainNot`: negation domain, contains a single child.
    Not(NotDomain),
    /// `DomainAnd` / `DomainOr`: n-ary operator with at least 2 children.
    Nary(NaryDomain),
    /// `DomainCustom`.
    Custom(DomainCustom),
    /// `DomainCondition`.
    Condition(DomainCondition),
}

impl Domain {
    /// `Domain.TRUE`.
    pub fn true_() -> Domain {
        Domain::Bool(true)
    }

    /// `Domain.FALSE`.
    pub fn false_() -> Domain {
        Domain::Bool(false)
    }

    /// A negation of one child (`DomainNot(child)`).
    pub(crate) fn not_of(child: Domain) -> Domain {
        Domain::Not(NotDomain { child: Box::new(child), opt_level: OptimizationLevel::None })
    }

    /// Build a domain AST from a list representation, a bool, or a domain
    /// value (`Domain(arg)`).
    ///
    /// ```text
    /// Domain([('a', '=', 5), ('b', '=', 8)])
    /// Domain('a', '=', 5) & Domain('b', '=', 8)
    /// Domain.AND([Domain('a', '=', 5), *other_domains, Domain.TRUE])
    /// ```
    ///
    /// By default, the special operators `any!` and `not any!` are allowed in
    /// domain conditions (`Domain('a', 'any!', dom)`) but not in domain lists
    /// (`Domain([('a', 'any!', dom)])`) — use [`Domain::new_internal`] for
    /// those (Python `Domain(..., internal=True)`).
    pub fn new(arg: &Value) -> OdooResult<Domain> {
        Self::parse(arg, false)
    }

    /// `Domain(arg, internal=True)`: process subdomains when processing
    /// internal operators.
    pub fn new_internal(arg: &Value) -> OdooResult<Domain> {
        Self::parse(arg, true)
    }

    /// The 3-arguments form `Domain('a', '=', 5)`: a checked condition, or
    /// the TRUE / FALSE leaves.
    pub fn leaf(field_expr: &Value, operator: &Value, value: &Value) -> OdooResult<Domain> {
        if let Some(field_expr) = field_expr.as_str() {
            let operator = operator.to_string();
            // a query token stands for the `Query` of a search method, an SQL
            // token for a statement (Python keeps the objects in the leaf)
            let value = match crate::query::Query::from_token(value) {
                Some(query) => CondValue::Query(query),
                None => match super::sql_token::from_token(value) {
                    Some(sql) => CondValue::Sql(sql),
                    None => CondValue::Value(value.clone()),
                },
            };
            return DomainCondition::new(field_expr, operator, value).checked().map(Domain::Condition);
        }
        // special cases like True/False constants
        if is_true_leaf(field_expr, &operator.to_string(), value) {
            return Ok(Self::true_());
        }
        if is_false_leaf(field_expr, &operator.to_string(), value) {
            return Ok(Self::false_());
        }
        Err(OdooError::internal(format!(
            "Domain() invalid arguments: ({}, {}, {})",
            field_expr.py_repr(),
            operator.py_repr(),
            value.py_repr()
        )))
    }

    /// Build an (unchecked) condition domain
    /// (`DomainCondition(field_expr, operator, value)`).
    pub fn condition(field_expr: impl Into<String>, operator: impl Into<String>, value: impl Into<CondValue>) -> Domain {
        Domain::Condition(DomainCondition::new(field_expr, operator, value.into()))
    }

    /// The parse loop of `Domain.__new__`.
    fn parse(arg: &Value, internal: bool) -> OdooResult<Domain> {
        match arg {
            Value::Bool(true) => return Ok(Self::true_()),
            Value::Bool(false) => return Ok(Self::false_()),
            Value::Array(items) if items.is_empty() => return Ok(Self::true_()), // arg == []
            _ => {}
        }
        let items = match arg {
            Value::Array(items) | Value::Tuple(items) => items,
            _ => {
                return Err(OdooError::internal(format!(
                    "Domain() invalid argument type for domain: {}",
                    arg.py_repr()
                )))
            }
        };
        let mut stack: Vec<Domain> = Vec::new();
        for item in items.iter().rev() {
            let triple = match item {
                Value::Array(parts) | Value::Tuple(parts) if parts.len() == 3 => Some(parts),
                _ => None,
            };
            if let Some(parts) = triple {
                if internal {
                    // process subdomains when processing internal operators
                    let (field, operator, value) = (&parts[0], &parts[1], &parts[2]);
                    if matches!(
                        operator.as_str(),
                        Some("any") | Some("any!") | Some("not any") | Some("not any!")
                    ) && matches!(value, Value::Array(_) | Value::Tuple(_))
                    {
                        let sub_domain = Domain::parse(value, true)?;
                        let condition = DomainCondition::new(
                            field.to_string(),
                            operator.to_string(),
                            CondValue::Domain(Box::new(sub_domain)),
                        );
                        stack.push(Domain::Condition(condition.checked()?));
                        continue;
                    }
                } else if matches!(
                    parts[1].as_str(),
                    Some(op) if INTERNAL_CONDITION_OPERATORS.contains(&op)
                ) {
                    // internal operators are not accepted
                    return Err(OdooError::internal(format!(
                        "Domain() invalid item in domain: {}",
                        item.py_repr()
                    )));
                }
                stack.push(Self::leaf(&parts[0], &parts[1], &parts[2])?);
            } else if item.as_str() == Some(NaryKind::And.operator()) {
                let a = stack.pop().ok_or_else(|| Self::malformed(arg))?;
                let b = stack.pop().ok_or_else(|| Self::malformed(arg))?;
                stack.push(a.and_(b));
            } else if item.as_str() == Some(NaryKind::Or.operator()) {
                let a = stack.pop().ok_or_else(|| Self::malformed(arg))?;
                let b = stack.pop().ok_or_else(|| Self::malformed(arg))?;
                stack.push(a.or_(b));
            } else if item.as_str() == Some("!") {
                let child = stack.pop().ok_or_else(|| Self::malformed(arg))?;
                stack.push(Self::not_of(child));
            } else {
                return Err(OdooError::internal(format!(
                    "Domain() invalid item in domain: {}",
                    item.py_repr()
                )));
            }
        }
        // keep the order and simplify already
        if stack.len() == 1 {
            return Ok(stack.pop().unwrap());
        }
        stack.reverse();
        Ok(Self::and_all(stack))
    }

    fn malformed(arg: &Value) -> OdooError {
        OdooError::internal(format!("Domain() malformed domain {}", arg.py_repr()))
    }

    /// `Domain.AND(items)`: build the conjuction of domains.
    pub fn and_all(items: impl IntoIterator<Item = Domain>) -> Domain {
        NaryDomain::apply(NaryKind::And, items)
    }

    /// `Domain.AND(domain_list_value)`: same, from a `Value` holding a list
    /// of domains (`Domain(item)` per item).
    pub fn and_values(items: &Value) -> OdooResult<Domain> {
        let items = items.as_slice().ok_or_else(|| OdooError::internal("Domain.AND() expects a list"))?;
        let domains = items.iter().map(Domain::new).collect::<OdooResult<Vec<_>>>()?;
        Ok(Self::and_all(domains))
    }

    /// `Domain.OR(items)`: build the disjuction of domains.
    pub fn or_all(items: impl IntoIterator<Item = Domain>) -> Domain {
        NaryDomain::apply(NaryKind::Or, items)
    }

    /// `Domain.OR(domain_list_value)`: same, from a `Value` holding a list of
    /// domains.
    pub fn or_values(items: &Value) -> OdooResult<Domain> {
        let items = items.as_slice().ok_or_else(|| OdooError::internal("Domain.OR() expects a list"))?;
        let domains = items.iter().map(Domain::new).collect::<OdooResult<Vec<_>>>()?;
        Ok(Self::or_all(domains))
    }

    /// `Domain.custom(...)`: create a custom domain.
    ///
    /// - `to_sql`: callable(table) that returns the SQL
    /// - `predicate`: callable(record) that checks whether a record is kept
    ///   when filtering
    /// - `optimize`: callable(custom_domain, model) that runs for full
    ///   optimization in order to translate to a normal domain
    pub fn custom(
        to_sql: Option<CustomSql>,
        predicate: Option<CustomPredicate>,
        optimize: Option<CustomOptimize>,
    ) -> OdooResult<Domain> {
        Ok(Domain::Custom(DomainCustom::new(to_sql, predicate, optimize)?))
    }

    /// `self & other` (`__and__`).
    pub fn and_(self, other: Domain) -> Domain {
        match self {
            // DomainBool absorbs
            Domain::Bool(true) => other,
            Domain::Bool(false) => Domain::Bool(false),
            Domain::Nary(nary) if nary.kind == NaryKind::And => match other {
                // simple optimization to append children
                Domain::Nary(other) if other.kind == NaryKind::And => {
                    let mut children = nary.children;
                    children.extend(other.children);
                    Domain::Nary(NaryDomain { kind: NaryKind::And, children, opt_level: OptimizationLevel::None })
                }
                _ => NaryDomain::apply(NaryKind::And, [Domain::Nary(nary), other]),
            },
            other_kind => NaryDomain::apply(NaryKind::And, [other_kind, other]),
        }
    }

    /// `self | other` (`__or__`).
    pub fn or_(self, other: Domain) -> Domain {
        match self {
            Domain::Bool(true) => Domain::Bool(true),
            Domain::Bool(false) => other,
            Domain::Nary(nary) if nary.kind == NaryKind::Or => match other {
                // simple optimization to append children
                Domain::Nary(other) if other.kind == NaryKind::Or => {
                    let mut children = nary.children;
                    children.extend(other.children);
                    Domain::Nary(NaryDomain { kind: NaryKind::Or, children, opt_level: OptimizationLevel::None })
                }
                _ => NaryDomain::apply(NaryKind::Or, [Domain::Nary(nary), other]),
            },
            other_kind => NaryDomain::apply(NaryKind::Or, [other_kind, other]),
        }
    }

    /// `~self` (`__invert__`).
    pub fn not(self) -> Domain {
        match self {
            Domain::Bool(true) => Domain::Bool(false),
            Domain::Bool(false) => Domain::Bool(true),
            Domain::Not(not) => *not.child, // double negation
            Domain::Nary(nary) => {
                // INVERSE(~child for child in children)
                let children = nary.children.into_iter().map(Domain::not).collect();
                Domain::Nary(NaryDomain { kind: nary.kind.inverse(), children, opt_level: OptimizationLevel::None })
            }
            Domain::Condition(condition) => condition.invert(),
            custom => Self::not_of(custom),
        }
    }

    /// `_negate(model)`: apply (propagate) negation onto this domain.
    pub fn negate(self, model: &Records) -> OdooResult<Domain> {
        match self {
            Domain::Condition(condition) => condition.negate(model),
            // Python: DomainNary._negate — INVERSE(_negate of each child)
            Domain::Nary(nary) => {
                let children =
                    nary.children.into_iter().map(|child| child.negate(model)).collect::<OdooResult<Vec<_>>>()?;
                Ok(Domain::Nary(NaryDomain::new(nary.kind.inverse(), children)))
            }
            domain => Ok(domain.not()),
        }
    }

    /// Whether the domain is TRUE (`is_true`).
    pub fn is_true(&self) -> bool {
        matches!(self, Domain::Bool(true))
    }

    /// Whether the domain is FALSE (`is_false`).
    pub fn is_false(&self) -> bool {
        matches!(self, Domain::Bool(false))
    }

    /// Whether this domain is a simple condition (`is_condition`), matching
    /// the `field_expr` (if given), the `operator` (if given), and the value
    /// check (if given). Empty strings / slices / `None` are wildcards.
    pub fn is_condition(
        &self,
        field_expr: &str,
        operator: &[&str],
        value: Option<&dyn Fn(&CondValue) -> bool>,
    ) -> bool {
        let Some(condition) = self.as_condition() else { return false };
        condition.is_condition(field_expr, operator, value)
    }

    /// The condition, if this domain is one.
    pub fn as_condition(&self) -> Option<&DomainCondition> {
        match self {
            Domain::Condition(condition) => Some(condition),
            _ => None,
        }
    }

    /// The nary node, if this domain is an AND / OR.
    pub fn as_nary(&self) -> Option<&NaryDomain> {
        match self {
            Domain::Nary(nary) => Some(nary),
            _ => None,
        }
    }

    /// The child of a negation, if this domain is a NOT.
    pub fn as_not(&self) -> Option<&Domain> {
        match self {
            Domain::Not(not) => Some(&not.child),
            _ => None,
        }
    }

    /// The custom domain, if this domain is one.
    pub fn as_custom(&self) -> Option<&DomainCustom> {
        match self {
            Domain::Custom(custom) => Some(custom),
            _ => None,
        }
    }

    /// Yield the simple conditions of the domain (`iter_conditions`).
    pub fn iter_conditions(&self) -> Vec<&DomainCondition> {
        let mut conditions = Vec::new();
        self.collect_conditions(&mut conditions);
        conditions
    }

    fn collect_conditions<'a>(&'a self, conditions: &mut Vec<&'a DomainCondition>) {
        match self {
            Domain::Bool(_) | Domain::Custom(_) => {}
            Domain::Not(not) => not.child.collect_conditions(conditions),
            Domain::Nary(nary) => {
                for child in &nary.children {
                    child.collect_conditions(conditions);
                }
            }
            Domain::Condition(condition) => conditions.push(condition),
        }
    }

    /// Map a function to each condition and return the combined result
    /// (`map_conditions`).
    pub fn map_conditions(&self, function: &mut impl FnMut(&DomainCondition) -> Domain) -> Domain {
        match self {
            Domain::Bool(_) | Domain::Custom(_) => self.clone(),
            Domain::Not(not) => Self::not_of(not.child.map_conditions(function)),
            Domain::Nary(nary) => {
                let children = nary.children.iter().map(|child| child.map_conditions(function)).collect::<Vec<_>>();
                NaryDomain::apply(nary.kind, children)
            }
            Domain::Condition(condition) => function(condition),
        }
    }

    /// The polish-notation domain list (`__iter__`, `list(domain)`) — the
    /// legacy two-level syntax.
    pub fn iter_legacy(&self) -> Vec<Value> {
        let mut items = Vec::new();
        self.collect_legacy(&mut items);
        items
    }

    fn collect_legacy(&self, items: &mut Vec<Value>) {
        match self {
            Domain::Bool(true) => items.push(Value::from_vec([Value::Int(1), Value::from("="), Value::Int(1)])),
            Domain::Bool(false) => items.push(Value::from_vec([Value::Int(0), Value::from("="), Value::Int(1)])),
            Domain::Not(not) => {
                items.push(Value::from("!"));
                not.child.collect_legacy(items);
            }
            Domain::Nary(nary) => {
                for _ in 1..nary.children.len() {
                    items.push(Value::from(nary.kind.operator()));
                }
                for child in &nary.children {
                    child.collect_legacy(items);
                }
            }
            Domain::Custom(_) => {
                // Python: `yield self` — the object itself; represented by its repr
                items.push(Value::from("<DomainCustom>"));
            }
            Domain::Condition(condition) => items.push(condition.to_legacy_value()),
        }
    }

    /// The current optimization level (`_opt_level`).
    pub fn opt_level(&self) -> OptimizationLevel {
        match self {
            Domain::Bool(_) => OptimizationLevel::Full,
            Domain::Not(not) => not.opt_level,
            Domain::Nary(nary) => nary.opt_level,
            Domain::Custom(custom) => custom.opt_level,
            Domain::Condition(condition) => condition.opt_level,
        }
    }

    pub(crate) fn with_opt_level(self, opt_level: OptimizationLevel) -> Domain {
        match self {
            Domain::Bool(_) => self, // DomainBool is always FULL
            Domain::Not(mut not) => {
                not.opt_level = opt_level;
                Domain::Not(not)
            }
            Domain::Nary(mut nary) => {
                nary.opt_level = opt_level;
                Domain::Nary(nary)
            }
            Domain::Custom(mut custom) => {
                custom.opt_level = opt_level;
                Domain::Custom(custom)
            }
            Domain::Condition(mut condition) => {
                condition.opt_level = opt_level;
                Domain::Condition(condition)
            }
        }
    }

    /// Perform optimizations of the node given a model (`optimize`): the
    /// BASIC level, transaction-independent, based on the fields definitions.
    pub fn optimize<'a>(&'a self, model: &'a Records) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(self._optimize(model, OptimizationLevel::Basic))
    }

    /// Perform optimizations of the node given a model (`optimize_dynamic`):
    /// expands dynamic values like relative dates.
    pub fn optimize_dynamic<'a>(&'a self, model: &'a Records) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(self._optimize(model, OptimizationLevel::DynamicValues))
    }

    /// Perform optimizations of the node given a model (`optimize_full`):
    /// basic and advanced optimizations, which may rely on model-specific
    /// overrides (search methods of fields, etc.).
    ///
    /// The `search_domain` is the whole domain the user provided for
    /// searching. The context keeps the domain in its legacy list form; a
    /// `None` search domain sets the key to null, like Python's
    /// `with_context(search_domain=None)`.
    pub fn optimize_full<'a>(
        &'a self,
        model: &'a Records,
        search_domain: Option<Domain>,
    ) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(async move {
            let mut model = model.clone();
            let wanted = search_domain.as_ref().map(|d| Value::from_vec(d.iter_legacy()));
            let current = model.env().context().get("search_domain");
            // Python: if search_domain is not model.env.context.get('search_domain')
            let same = match (&wanted, current) {
                (Some(w), Some(c)) => w.py_eq(c),
                (None, None) => true,
                _ => false,
            };
            if !same {
                model = model.with_context(vals! {"search_domain": wanted.unwrap_or_else(|| null)});
            }
            self._optimize(&model, OptimizationLevel::Full).await
        })
    }

    /// Reach a fixed-point by applying the optimizations for the next level
    /// on the node until we reach a stable node at the given level
    /// (`_optimize`).
    pub(crate) fn _optimize<'a>(
        &'a self,
        model: &'a Records,
        level: OptimizationLevel,
    ) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(self._optimize_inner(model, level))
    }

    async fn _optimize_inner(&self, model: &Records, level: OptimizationLevel) -> OdooResult<Domain> {
        let mut domain = self.clone();
        let mut count = 0;
        while domain.opt_level() < level {
            count += 1;
            if count > MAX_OPTIMIZE_ITERATIONS {
                return Err(OdooError::internal("Domain.optimize: too many loops"));
            }
            let next_level = domain.opt_level().next_level();
            let previous = domain.clone();
            domain = domain._optimize_step(model, next_level).await?;
            // set the optimization level if necessary (unlike DomainBool, for instance)
            if domain == previous && domain.opt_level() < next_level {
                domain = domain.with_opt_level(next_level);
            }
        }
        Ok(domain)
    }

    /// Implementation of the optimization for one level, per node type
    /// (`_optimize_step`).
    pub(crate) fn _optimize_step<'a>(
        &'a self,
        model: &'a Records,
        level: OptimizationLevel,
    ) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(async move {
            match self {
                Domain::Bool(_) => Ok(self.clone()),
                Domain::Not(not) => {
                    // self.child._optimize(model, level)._negate(model)
                    Ok(not.child._optimize(model, level).await?.negate(model)?)
                }
                Domain::Nary(nary) => nary.optimize_step(model, level).await,
                Domain::Custom(custom) => custom.optimize_step(model, level).await,
                Domain::Condition(condition) => condition.optimize_step(model, level).await,
            }
        })
    }

    /// Build the SQL to inject into the query (`_to_sql`). The domain should
    /// be optimized first.
    ///
    /// The async form is required by the condition leaves: the port's
    /// `check_field_access` and `Field.condition_to_sql` are `async` (the
    /// relational conditions add joins to the query). The recursion is boxed
    /// (an async fn cannot recurse).
    pub fn to_sql<'a>(&'a self, table: &'a TableSQL) -> crate::fields::BoxedFieldFuture<'a, SQL> {
        Box::pin(async move {
            match self {
                Domain::Bool(true) => SQL::new("TRUE"),
                Domain::Bool(false) => SQL::new("FALSE"),
                Domain::Not(not) => {
                    SQL::format("(%s) IS NOT TRUE", [SqlArg::Sql(not.child.to_sql(table).await?)])
                }
                Domain::Nary(nary) => {
                    let mut parts: Vec<SqlArg> = Vec::with_capacity(nary.children.len() * 2 - 1);
                    for (index, child) in nary.children.iter().enumerate() {
                        if index > 0 {
                            parts.push(SqlArg::Sql(nary.kind.operator_sql()?));
                        }
                        parts.push(SqlArg::Sql(child.to_sql(table).await?));
                    }
                    let joined = SQL::new(" ")?.join(parts)?;
                    SQL::format("(%s)", [SqlArg::Sql(joined)])
                }
                Domain::Custom(custom) => custom.to_sql(table).await,
                Domain::Condition(condition) => condition.to_sql(table).await,
            }
        })
    }

    /// Validates that the current domain is correct or raises an exception
    /// (`validate`).
    pub async fn validate(&self, model: &Records) -> OdooResult<()> {
        // just execute the optimization code that goes through all the fields;
        // the search domain is set to False to avoid performing searches
        let table = Query::new(Some(model), None, None)?.table();
        let sql = self.optimize_full(model, Some(Domain::false_())).await?.to_sql(&table).await?;
        let _ = sql;
        Ok(())
    }
}

impl NaryDomain {
    /// `DomainNary(children)`: create the n-ary domain with at least 2
    /// conditions.
    pub fn new(kind: NaryKind, children: Vec<Domain>) -> NaryDomain {
        assert!(children.len() >= 2, "an nary domain needs at least two children");
        NaryDomain { kind, children, opt_level: OptimizationLevel::None }
    }

    /// `DomainAnd.apply(items)` / `DomainOr.apply(items)`: return the result
    /// of combining AND/OR to a collection of domains.
    pub fn apply(kind: NaryKind, items: impl IntoIterator<Item = Domain>) -> Domain {
        let children = NaryDomain::flatten(kind, items);
        if children.len() == 1 {
            return children.into_iter().next().unwrap();
        }
        Domain::Nary(NaryDomain::new(kind, children))
    }

    /// `DomainNary._flatten(children)`: an equivalent list of domains with
    /// respect to the boolean operation: boolean subdomains are simplified
    /// (neutral elements are dropped, a dominant one collapses the node),
    /// and subdomains of the same kind are flattened into the list. The
    /// returned list is never empty.
    pub fn flatten(kind: NaryKind, items: impl IntoIterator<Item = Domain>) -> Vec<Domain> {
        let zero = kind.zero();
        let mut result: Vec<Domain> = Vec::new();
        for child in items {
            match child {
                Domain::Bool(value) => {
                    let is_zero = (value && zero.is_true()) || (!value && zero.is_false());
                    if !is_zero {
                        // a dominant boolean: the whole nary collapses to it
                        return vec![Domain::Bool(value)];
                    }
                    // child == ZERO: dropped
                }
                Domain::Nary(nary) if nary.kind == kind => {
                    // same kind, flatten
                    result.extend(nary.children);
                }
                _ => result.push(child),
            }
        }
        if result.is_empty() {
            vec![zero]
        } else {
            result
        }
    }

    /// `_optimize_step` of an n-ary domain.
    pub(crate) fn optimize_step<'a>(
        &'a self,
        model: &'a Records,
        level: OptimizationLevel,
    ) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(async move {
            // optimize children
            let mut optimized = Vec::with_capacity(self.children.len());
            for child in &self.children {
                optimized.push(child._optimize(model, level).await?);
            }
            let mut children = NaryDomain::flatten(self.kind, optimized);
            let size = children.len();
            // Python compares the children by identity (`operator.is_`): a
            // child that is "the same object" after `_optimize` carries its
            // raised optimization level, because the Python objects are
            // mutated in place. The port's domains are immutable values, so
            // "the same" means structurally equal *and* at the same level
            // (`is_same_object`): a child that only changed level must be
            // kept, otherwise the node would be leveled up over children
            // left behind
            let unchanged = |children: &[Domain]| {
                self.children.len() == children.len()
                    && self.children.iter().zip(children).all(|(before, after)| is_same_object(before, after))
            };
            if size > 1 {
                // nary-optimizations are independent of the level, so if BASIC
                // was performed and all children are exactly the same, there
                // is no need to try to merge them again
                if level > OptimizationLevel::Basic && unchanged(&children) {
                    return Ok(Domain::Nary(self.clone()));
                }
                // sort children in order to ease their grouping by field and operator
                children.sort_by_key(super::optimize::_optimize_nary_sort_key);
                // run optimizations until some merge happens
                for merge in super::optimize::merge_optimizations() {
                    let merged = merge(self.kind, &children, model).await?;
                    if merged.len() < children.len() {
                        children = merged;
                        break;
                    }
                }
                // if no change, skip creation of a new object
                if unchanged(&children) {
                    return Ok(Domain::Nary(self.clone()));
                }
            }
            Ok(NaryDomain::apply(self.kind, children))
        })
    }
}

impl DomainCustom {
    /// `DomainCustom(sql, filtered, optimize_func)`.
    pub fn new(
        sql: Option<CustomSql>,
        filtered: Option<CustomPredicate>,
        optimize_func: Option<CustomOptimize>,
    ) -> OdooResult<DomainCustom> {
        if sql.is_none() && optimize_func.is_none() {
            return Err(OdooError::internal("Need optimization or sql function"));
        }
        let opt_level = if optimize_func.is_none() { OptimizationLevel::Full } else { OptimizationLevel::DynamicValues };
        Ok(DomainCustom { sql, filtered, optimize_func, opt_level })
    }

    /// `_optimize_step`: run the optimize function at the FULL level.
    pub(crate) fn optimize_step<'a>(
        &'a self,
        model: &'a Records,
        level: OptimizationLevel,
    ) -> BoxedFieldFuture<'a, Domain> {
        Box::pin(async move {
            if level == OptimizationLevel::Full {
                if let Some(optimize_func) = &self.optimize_func {
                    return optimize_func(self, model).await;
                }
            }
            Ok(Domain::Custom(self.clone()))
        })
    }

    /// `_to_sql`: the custom SQL (asserts the domain was fully optimized).
    /// `async` like the rest of the field SQL (the custom closures may run
    /// searches — the restricted-`search_domain` one does).
    pub(crate) fn to_sql<'a>(&'a self, table: &'a TableSQL) -> BoxedFieldFuture<'a, SQL> {
        Box::pin(async move {
            match &self.sql {
                Some(sql) => sql(table).await,
                None => Err(OdooError::internal("Must fully optimize before generating the query")),
            }
        })
    }
}

/// `__eq__` of each Python class, structural: value equality for booleans,
/// nary domains, and conditions; the same closures (identity) for custom
/// domains. (Python raises in `Domain.__eq__`; only the subclasses are
/// comparable.)
impl PartialEq for Domain {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Domain::Bool(a), Domain::Bool(b)) => a == b,
            (Domain::Not(a), Domain::Not(b)) => a == b,
            (Domain::Nary(a), Domain::Nary(b)) => a.kind == b.kind && a.children == b.children,
            (Domain::Custom(a), Domain::Custom(b)) => {
                let sql_eq = match (&a.sql, &b.sql) {
                    (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                    (None, None) => true,
                    _ => false,
                };
                let filtered_eq = match (&a.filtered, &b.filtered) {
                    (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                    (None, None) => true,
                    _ => false,
                };
                let optimize_eq = match (&a.optimize_func, &b.optimize_func) {
                    (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                    (None, None) => true,
                    _ => false,
                };
                sql_eq && filtered_eq && optimize_eq
            }
            (Domain::Condition(a), Domain::Condition(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for Domain {}

/// Whether two domains are "the same object" in the sense of the identity
/// checks of the Python optimizer (`operator.is_`, `domain is value`):
/// structurally equal *and* at the same optimization level, sub-domains
/// included. Python mutates the domain objects in place when it optimizes
/// them, so a structurally equal value at another level is, in the port, a
/// more optimized object that must be kept (the plain equality ignores the
/// level, like Python's `__eq__`).
pub(crate) fn is_same_object(a: &Domain, b: &Domain) -> bool {
    if a != b || a.opt_level() != b.opt_level() {
        return false;
    }
    match (a, b) {
        (Domain::Not(x), Domain::Not(y)) => is_same_object(&x.child, &y.child),
        (Domain::Nary(x), Domain::Nary(y)) => {
            x.children.len() == y.children.len() && x.children.iter().zip(&y.children).all(|(p, q)| is_same_object(p, q))
        }
        (Domain::Condition(x), Domain::Condition(y)) => match (&x.value, &y.value) {
            (CondValue::Domain(p), CondValue::Domain(q)) => is_same_object(p, q),
            _ => true,
        },
        _ => true,
    }
}

impl PartialEq for NotDomain {
    /// `__eq__`: `self is other or (isinstance(other, DomainNot) and
    /// self.child == other.child)` — the level is not part of the equality.
    fn eq(&self, other: &Self) -> bool {
        self.child == other.child
    }
}

impl Eq for NotDomain {}

impl PartialEq for DomainCondition {
    /// `__eq__`: same field expression, same operator, and equal values of
    /// the same class (`value.__class__ is other.value.__class__`).
    fn eq(&self, other: &Self) -> bool {
        use CondValue::*;
        let same_class = matches!(
            (&self.value, &other.value),
            (Value(_), Value(_)) | (Set(_), Set(_)) | (Domain(_), Domain(_)) | (Query(_), Query(_)) | (Sql(_), Sql(_))
        );
        self.field_expr == other.field_expr
            && self.operator == other.operator
            && same_class
            && match (&self.value, &other.value) {
                (Value(a), Value(b)) => a.py_eq(b),
                (Set(a), Set(b)) => a == b,
                (Domain(a), Domain(b)) => a == b,
                // queries and SQL compare by identity in Python; equal here
                // only matters for the structural optimizations
                _ => true,
            }
    }
}

impl Eq for DomainCondition {}

impl From<DomainCondition> for Domain {
    fn from(condition: DomainCondition) -> Domain {
        Domain::Condition(condition)
    }
}

impl fmt::Display for Domain {
    /// `__repr__`: the representation of the object as the old-style list.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", Value::from_vec(self.iter_legacy()).py_repr())
    }
}

impl fmt::Debug for Domain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

impl std::ops::BitAnd for Domain {
    type Output = Domain;
    /// `Domain & Domain`.
    fn bitand(self, rhs: Domain) -> Domain {
        self.and_(rhs)
    }
}

impl std::ops::BitOr for Domain {
    type Output = Domain;
    /// `Domain | Domain`.
    fn bitor(self, rhs: Domain) -> Domain {
        self.or_(rhs)
    }
}

impl std::ops::Not for Domain {
    type Output = Domain;
    /// `~Domain`.
    fn not(self) -> Domain {
        Domain::not(self)
    }
}

impl DomainCondition {
    /// `DomainCondition(field_expr, operator, value)` (internal init).
    pub(crate) fn new(field_expr: impl Into<String>, operator: impl Into<String>, value: CondValue) -> DomainCondition {
        DomainCondition {
            field_expr: field_expr.into(),
            operator: operator.into(),
            value,
            opt_level: OptimizationLevel::None,
        }
    }

    /// Validate `self` and return it if correct, otherwise raise an
    /// exception (`checked`).
    pub(crate) fn checked(self) -> OdooResult<DomainCondition> {
        if self.field_expr.is_empty() {
            return Err(self._raise_type("Empty field name"));
        }
        if !CONDITION_OPERATORS.contains(self.operator.as_str()) {
            return Err(self._raise("Invalid operator"));
        }
        // check already the consistency for domain manipulation
        // these are common mistakes and optimizations, do them here to avoid
        // recreating the domain
        // - NewId is not a value
        // - records are not accepted, use values (impossible in the port: a
        //   `Value` cannot hold a recordset)
        // - Query and Domain values should be using a relational operator
        let mut new_value: Option<CondValue> = None;
        let mut new_operator: Option<String> = None;
        if let CondValue::Value(v) = &self.value {
            if v.is_null() {
                new_value = Some(CondValue::Value(Value::Bool(false)));
            } else if crate::identifiers::NewId::from_value(v).is_some() {
                log::warn!(
                    "Domains don't support NewId, use .ids instead, for {}",
                    Value::from_vec(self.to_legacy_value_items()).py_repr()
                );
                new_operator = Some(
                    if NEGATIVE_CONDITION_OPERATORS.contains_key(self.operator.as_str()) {
                        "not in"
                    } else {
                        "in"
                    }
                    .to_string(),
                );
                new_value = Some(CondValue::Set(OrderedSet::default()));
            }
        }
        if let CondValue::Domain(_) | CondValue::Query(_) | CondValue::Sql(_) = &self.value {
            if !matches!(self.operator.as_str(), "any" | "not any" | "any!" | "not any!" | "in" | "not in") {
                // accept SQL object in the right part for simple operators
                // use case: compare 2 fields
                log::warn!(
                    "The domain condition {} should use the 'any' or 'not any' operator.",
                    Value::from_vec(self.to_legacy_value_items()).py_repr()
                );
            }
        }
        match (new_value, new_operator) {
            (None, None) => Ok(self),
            (value, operator) => Ok(DomainCondition {
                field_expr: self.field_expr,
                operator: operator.unwrap_or(self.operator),
                value: value.unwrap_or(self.value),
                opt_level: self.opt_level,
            }),
        }
    }

    /// `__invert__`: inverse the operator for simple fields (not
    /// expressions); inequalities are handled in `negate`.
    pub(crate) fn invert(&self) -> Domain {
        if !self.field_expr.contains('.') {
            if let Some(neg_op) = _INVERSE_OPERATOR.get(self.operator.as_str()) {
                return Domain::Condition(DomainCondition::new(
                    self.field_expr.clone(),
                    *neg_op,
                    self.value.clone(),
                ));
            }
        }
        Domain::not_of(Domain::Condition(self.clone()))
    }

    /// `_negate(model)`: inverse of the operators is handled by construction,
    /// except for inequalities for which we must know the field's type.
    pub(crate) fn negate(&self, model: &Records) -> OdooResult<Domain> {
        if let Some(neg_op) = inverse_inequality(self.operator.as_str()) {
            // Inverse and add a self "or field is null" when the field does
            // not have a falsy value. Having a falsy value is handled
            // correctly in the SQL generation.
            let condition = DomainCondition::new(self.field_expr.clone(), neg_op, self.value.clone());
            let field = self.field(model)?;
            let falsy_is_none = super::condition::field_falsy_is_none(field);
            if falsy_is_none {
                let is_null = DomainCondition::new(
                    self.field_expr.clone(),
                    "in",
                    CondValue::Set(OrderedSet::new([Value::Bool(false)])),
                );
                return Ok(Domain::Condition(is_null).or_(Domain::Condition(condition)));
            }
            return Ok(Domain::Condition(condition));
        }
        Ok(Domain::not_of(Domain::Condition(self.clone())))
    }

    /// `__iter__` item: the `(field_expr, operator, value)` triple, with
    /// collection and domain values changed into lists.
    pub(crate) fn to_legacy_value(&self) -> Value {
        Value::from_vec(self.to_legacy_value_items())
    }

    fn to_legacy_value_items(&self) -> Vec<Value> {
        vec![
            Value::from(self.field_expr.as_str()),
            Value::from(self.operator.as_str()),
            self.value.to_legacy(),
        ]
    }

    /// `is_condition`: whether the condition matches the `field_expr` (if
    /// given), the `operator` list (if given) and the value check (if given).
    pub(crate) fn is_condition(
        &self,
        field_expr: &str,
        operator: &[&str],
        value: Option<&dyn Fn(&CondValue) -> bool>,
    ) -> bool {
        (field_expr.is_empty() || self.field_expr == field_expr)
            && (operator.is_empty() || operator.contains(&self.operator.as_str()))
            && value.map_or(true, |check| check(&self.value))
    }

    /// `_raise`: build an error message for this condition.
    pub(crate) fn _raise(&self, message: &str) -> OdooError {
        OdooError::internal(format!(
            "{message} in condition ({:?}, {:?}, {})",
            self.field_expr,
            self.operator,
            self.value_debug(),
        ))
    }

    /// `_raise(error=TypeError)`.
    pub(crate) fn _raise_type(&self, message: &str) -> OdooError {
        // Python raises a TypeError; the port has one error type
        self._raise(message)
    }

    pub(in crate::domains) fn value_debug(&self) -> String {
        match &self.value {
            CondValue::Value(v) => v.py_repr(),
            other => format!("{other:?}"),
        }
    }
}

/// `_INVERSE_INEQUALITY.get(operator)` (Python `_INVERSE_INEQUALITY`).
fn inverse_inequality(operator: &str) -> Option<&'static str> {
    super::operators::_INVERSE_INEQUALITY.get(operator).copied()
}

/// `DomainCondition::from`: a condition domain from its parts.
pub(crate) fn condition_from(field_expr: impl Into<String>, operator: impl Into<String>, value: CondValue) -> Domain {
    Domain::Condition(DomainCondition::new(field_expr, operator, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cond(field: &str, operator: &str, value: i64) -> Domain {
        Domain::condition(field, operator, CondValue::from_value(Value::Int(value)))
    }

    fn vlist(items: &[Value]) -> Value {
        Value::from_vec(items.iter().cloned())
    }

    fn triple(field: &str, operator: &str, value: Value) -> Value {
        Value::from_vec([Value::from(field), Value::from(operator), value])
    }

    #[test]
    fn parse_list_form() {
        // Domain([('a', '=', 5), ('b', '=', 8)])
        let domain = Domain::new(&vlist(&[triple("a", "=", v!(5)), triple("b", "=", v!(8))])).unwrap();
        let nary = domain.as_nary().expect("an AND of two conditions");
        assert_eq!(nary.kind, NaryKind::And);
        assert_eq!(nary.children.len(), 2);
        // the polish-notation list round-trips
        let legacy = domain.iter_legacy();
        assert_eq!(legacy.len(), 3); // '&', cond, cond
        assert_eq!(legacy[0], v!("&"));
        let reparsed = Domain::new(&vlist(&legacy)).unwrap();
        assert_eq!(reparsed, domain);
    }

    #[test]
    fn parse_prefix_notation() {
        // ['&', '!', cond1, '|', cond2, cond3] == (~c1) & (c2 | c3)
        let c1 = triple("a", "=", v!(1));
        let c2 = triple("b", "=", v!(2));
        let c3 = triple("c", "=", v!(3));
        let domain = Domain::new(&vlist(&[v!("&"), v!("!"), c1, v!("|"), c2, c3])).unwrap();
        let expected = Domain::not_of(cond("a", "=", 1)).and_(cond("b", "=", 2).or_(cond("c", "=", 3)));
        assert_eq!(domain, expected);
        // malformed: an operator without enough operands
        assert!(Domain::new(&vlist(&[v!("&"), triple("a", "=", v!(1))])).is_err());
        // invalid item
        assert!(Domain::new(&vlist(&[v!("x")])).is_err());
    }

    #[test]
    fn parse_bool_forms() {
        assert_eq!(Domain::new(&Value::Bool(true)).unwrap(), Domain::true_());
        assert_eq!(Domain::new(&Value::Bool(false)).unwrap(), Domain::false_());
        assert_eq!(Domain::new(&v!([])).unwrap(), Domain::true_()); // arg == []
        // the TRUE / FALSE leaves are the 3-arguments form only
        assert_eq!(Domain::leaf(&v!(1), &v!("="), &v!(1)).unwrap(), Domain::true_()); // TRUE_LEAF
        assert_eq!(Domain::leaf(&v!(0), &v!("="), &v!(1)).unwrap(), Domain::false_()); // FALSE_LEAF
        // a flat [1, "=", 1] list is an invalid domain, like in Python
        assert!(Domain::new(&v!([1, "=", 1])).is_err());
        assert!(Domain::new(&v!((1, "=", 1))).is_err());
        assert!(Domain::new(&v!(5)).is_err());
        assert!(Domain::leaf(&v!(5), &v!("="), &v!(5)).is_err());
    }

    /// A search method's `[('id', 'in', query)]`: the query token in the
    /// legacy list becomes the condition's query, and the legacy list of that
    /// condition carries the query again as a token.
    #[test]
    fn parse_query_token() {
        let query = crate::query::Query::from_table("account_account", SQL::identifier("account_account").unwrap()).unwrap();
        let domain = Domain::new_internal(&vlist(&[triple("id", "in", query.to_token())])).unwrap();
        let condition = domain.as_condition().expect("one condition");
        assert_eq!(condition.operator, "in");
        let CondValue::Query(taken) = &condition.value else { panic!("the token is the query") };
        assert!(taken.ptr_eq(&query));
        let legacy = domain.iter_legacy();
        assert_eq!(legacy.len(), 1);
        let triple = match &legacy[0] {
            Value::Array(items) => items.clone(),
            other => panic!("a triple, got {other:?}"),
        };
        assert_eq!(triple[1], v!("in"));
        assert!(crate::query::Query::is_token(&triple[2]));
        // the legacy list parses back to the same query
        let reparsed = Domain::new_internal(&vlist(&legacy)).unwrap();
        let CondValue::Query(again) = &reparsed.as_condition().unwrap().value else { panic!("the query again") };
        assert!(again.ptr_eq(&query));
    }

    /// `[('res_id', 'in', SQL(...))]` (the `company_logo` of web): an SQL
    /// token in a legacy leaf becomes the statement of the condition and is
    /// written back as a token.
    #[test]
    fn parse_sql_token() {
        let sql = SQL::new("SELECT company_id FROM res_users WHERE id = 1").unwrap();
        let domain = Domain::new(&vlist(&[triple(
            "res_id",
            "in",
            crate::domains::sql_token::to_token(sql.clone()),
        )]))
        .unwrap();
        let condition = domain.as_condition().expect("one condition");
        let CondValue::Sql(taken) = &condition.value else { panic!("the token is the statement") };
        assert_eq!(taken.sql_tuple().0, "SELECT company_id FROM res_users WHERE id = 1");
        let legacy = domain.iter_legacy();
        let Value::Array(triple) = &legacy[0] else { panic!("a triple, got {:?}", legacy[0]) };
        assert!(crate::domains::sql_token::is_token(&triple[2]));
        // the legacy list parses back to the same statement
        let reparsed = Domain::new_internal(&vlist(&legacy)).unwrap();
        let CondValue::Sql(again) = &reparsed.as_condition().unwrap().value else { panic!("the statement again") };
        assert_eq!(again.sql_tuple().0, sql.sql_tuple().0);
    }

    #[test]
    fn internal_operators() {
        // 'any!' not accepted in a plain domain list
        assert!(Domain::new(&vlist(&[triple("a", "any!", v!([triple("b", "=", v!(1))]))])).is_err());
        // accepted with internal=True: the sub-list becomes a domain value
        let domain =
            Domain::new_internal(&vlist(&[triple("a", "any!", v!([triple("b", "=", v!(1))]))])).unwrap();
        let condition = domain.as_condition().unwrap();
        assert_eq!(condition.field_expr, "a");
        assert_eq!(condition.operator, "any!");
        assert!(matches!(condition.value, CondValue::Domain(_)));
    }

    #[test]
    fn leaf_builds_checked_conditions() {
        let domain = Domain::leaf(&v!("a"), &v!("="), &v!(5)).unwrap();
        let condition = domain.as_condition().unwrap();
        assert_eq!(condition.field_expr, "a");
        assert_eq!(condition.operator, "=");
        assert_eq!(condition.value.as_value(), Some(&Value::Int(5)));
        // None becomes False
        let domain = Domain::leaf(&v!("a"), &v!("="), &Value::Null).unwrap();
        assert_eq!(domain.as_condition().unwrap().value.as_value(), Some(&Value::Bool(false)));
        // invalid operator
        assert!(Domain::leaf(&v!("a"), &v!("nope"), &v!(5)).is_err());
        // empty field name
        assert!(Domain::leaf(&v!(""), &v!("="), &v!(5)).is_err());
        // a NewId value becomes 'in []'
        let new_id = crate::identifiers::NewId::new();
        let domain = Domain::leaf(&v!("a"), &v!("="), &new_id.to_value()).unwrap();
        let condition = domain.as_condition().unwrap();
        assert_eq!(condition.operator, "in");
        assert!(matches!(&condition.value, CondValue::Set(set) if set.is_empty()));
    }

    #[test]
    fn boolean_algebra() {
        let a = cond("a", "=", 1);
        let b = cond("b", "=", 2);
        // TRUE / FALSE absorb
        assert_eq!(Domain::true_().and_(a.clone()), a);
        assert_eq!(Domain::false_().and_(a.clone()), Domain::false_());
        assert_eq!(Domain::true_().or_(a.clone()), Domain::true_());
        assert_eq!(Domain::false_().or_(a.clone()), a.clone());
        // BitAnd / BitOr / Not operators
        assert_eq!((a.clone() & b.clone()).as_nary().unwrap().kind, NaryKind::And);
        assert_eq!((a.clone() | b.clone()).as_nary().unwrap().kind, NaryKind::Or);
        // AND of ANDs appends children, OR of ORs appends children
        let ab = a.clone().and_(b.clone());
        let c = cond("c", "=", 3);
        assert_eq!(ab.clone().and_(c.clone()).as_nary().unwrap().children.len(), 3);
        assert_eq!(a.clone().or_(b.clone()).or_(c).as_nary().unwrap().children.len(), 3);
        // double negation
        assert_eq!(Domain::not(Domain::not(a.clone())), a);
        // ~(a & b) == (~a | ~b): DomainNary.__invert__ inverts the children
        let inverted = Domain::not(a.clone().and_(b.clone()));
        let expected = cond("a", "!=", 1).or_(cond("b", "!=", 2));
        assert_eq!(inverted, expected);
        // AND drops its neutral elements
        let with_true = a.clone().and_(Domain::true_());
        assert_eq!(with_true, a.clone());
        // nary of only neutral elements collapses to the other constant
        assert_eq!(Domain::and_all([Domain::true_(), Domain::true_()]), Domain::true_());
        assert_eq!(Domain::and_all(Vec::<Domain>::new()), Domain::true_());
        assert_eq!(Domain::or_all(Vec::<Domain>::new()), Domain::false_());
    }

    #[test]
    fn condition_inversion() {
        // ('a', '=', 5) ~> ('a', '!=', 5) for simple fields
        assert_eq!(Domain::not(cond("a", "=", 5)), cond("a", "!=", 5));
        assert_eq!(Domain::not(cond("a", "in", 5)), cond("a", "not in", 5));
        // no direct inverse: NOT(...)
        let inverted = Domain::not(cond("a", "<", 5));
        assert!(inverted.as_not().is_some());
        // path expressions are not inverted directly
        let inverted = Domain::not(cond("a.b", "=", 5));
        assert!(inverted.as_not().is_some());
    }

    #[test]
    fn iter_and_map_conditions() {
        let domain = Domain::not_of(cond("a", "=", 1).or_(cond("b", "=", 2)));
        let conditions = domain.iter_conditions();
        assert_eq!(conditions.len(), 2);
        assert_eq!(conditions[0].field_expr, "a");
        assert_eq!(conditions[1].field_expr, "b");
        // map: rewrite every condition
        let mapped = domain.map_conditions(&mut |c| {
            Domain::condition(c.field_expr.clone(), "=", CondValue::from_value(Value::Int(42)))
        });
        assert_eq!(mapped.iter_conditions().len(), 2);
        assert!(mapped.iter_conditions().iter().all(|c| c.value.as_value() == Some(&Value::Int(42))));
        // bools and customs have no conditions
        assert!(Domain::true_().iter_conditions().is_empty());
    }

    #[test]
    fn is_condition_checks() {
        let domain = cond("partner_id", "=", 5);
        assert!(domain.is_condition("", &[], None));
        assert!(domain.is_condition("partner_id", &[], None));
        assert!(domain.is_condition("", &["=", "!="], None));
        assert!(!domain.is_condition("other", &[], None));
        assert!(!domain.is_condition("", &["!="], None));
        assert!(!domain.is_condition("", &[], Some(&|v| matches!(v, CondValue::Set(_)))));
        assert!(domain.is_condition("", &[], Some(&|v| v.as_value().is_some())));
        assert!(!Domain::true_().is_condition("partner_id", &[], None));
    }

    #[test]
    fn legacy_list_shapes() {
        let domain = cond("a", "=", 1).or_(cond("b", "=", 2));
        let legacy = domain.iter_legacy();
        assert_eq!(legacy, vec![v!("|"), triple("a", "=", v!(1)), triple("b", "=", v!(2))]);
        // display is the list repr
        assert_eq!(format!("{domain}"), Value::from_vec(legacy).py_repr());
        // NOT yields '!'
        let not = Domain::not_of(cond("a", "=", 1));
        assert_eq!(not.iter_legacy(), vec![v!("!"), triple("a", "=", v!(1))]);
    }

    #[tokio::test]
    async fn nary_sql() {
        let table = crate::query::Query::from_table("res_users", SQL::identifier("res_users").unwrap())
            .unwrap()
            .table();
        // conditions need the ORM fields of orm-core to produce SQL; the
        // booleans and the NOT wrapper are testable
        let negated = Domain::not_of(Domain::true_());
        assert_eq!(negated.to_sql(&table).await.unwrap().sql_tuple().0, "(TRUE) IS NOT TRUE");
        assert_eq!(Domain::true_().to_sql(&table).await.unwrap().sql_tuple().0, "TRUE");
        assert_eq!(Domain::false_().to_sql(&table).await.unwrap().sql_tuple().0, "FALSE");
    }

    #[test]
    fn optimization_levels_and_fixed_point() {
        use OptimizationLevel::*;
        assert_eq!(None.next_level(), Basic);
        assert_eq!(Basic.next_level(), DynamicValues);
        assert_eq!(DynamicValues.next_level(), Full);
    }

    #[tokio::test]
    async fn bool_is_already_fully_optimized() {
        use OptimizationLevel::*;
        // a bool is already FULL: optimize() returns it as is, at any level
        assert_eq!(Domain::true_().optimize(&test_records()).await.unwrap(), Domain::true_());
        assert_eq!(
            Domain::true_()._optimize(&test_records(), Full).await.unwrap(),
            Domain::true_()
        );
    }

    /// Python compares the optimized children by identity (`operator.is_`):
    /// a child that only changed level must be kept by the port, otherwise
    /// the n-ary node is leveled up over children left behind and `to_sql`
    /// refuses them ("Must fully optimize").
    #[tokio::test]
    async fn optimize_full_levels_up_the_children_of_an_nary() {
        let recs = test_records();
        let domain = cond("name", "=", 1).and_(cond("id", ">", 5)).or_(cond("id", "=", 9));
        let optimized = domain.optimize_full(&recs, None).await.unwrap();
        fn assert_fully_optimized(domain: &Domain) {
            assert_eq!(domain.opt_level(), OptimizationLevel::Full);
            if let Domain::Nary(nary) = domain {
                for child in &nary.children {
                    assert_fully_optimized(child);
                }
            }
        }
        assert_fully_optimized(&optimized);
        // a fixed point: optimizing again changes nothing
        assert_eq!(
            optimized.optimize_full(&recs, None).await.unwrap(),
            optimized
        );
        // and the SQL can be generated, like `_search` does (`Query::new` +
        // `domain.to_sql(&query.table())`, models_search.rs)
        let query = crate::query::Query::new(Some(&recs), None, None).unwrap();
        let sql = optimized.to_sql(&query.table()).await.unwrap().sql_tuple().0;
        assert!(sql.contains("\"res_partner\".\"name\""), "{sql}");
        assert!(sql.contains(" OR "), "{sql}");
    }

    use crate::fields::FieldDef;

    /// A minimal registry + detached superuser environment for the tests
    /// (`environments.rs::tests::test_registry` pattern).
    fn test_records() -> crate::records::Records {
        let mut registry = crate::registry::Registry::init("domain_test_db", Vec::new());
        let mut class = crate::model_class::ModelClass::new("res.partner", crate::model_class::ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        // the field attributes the SQL generation reads (table, column, store)
        let mut name = FieldDef::char("name");
        name.setup_attrs("res.partner", "name");
        class.fields.insert("name".into(), name);
        registry.models.insert("res.partner".into(), std::sync::Arc::new(class));
        let registry = std::sync::Arc::new(registry);
        let env = crate::environments::Environment::detached(std::sync::Arc::clone(&registry));
        env.model("res.partner")
    }
}

