//! Port of `odoo/orm/domains.py` (unit: orm-domain).
//!
//! The domain represents a first-order logical expression: an AST of n-ary
//! operators (AND, OR), the unary NOT, the boolean constants TRUE / FALSE,
//! custom (model-provided) domains, and simple conditions
//! `(expression, operator, value)`. This module normalizes domain lists,
//! validates and optimizes them against a model, and turns optimized
//! conditions into SQL.
//!
//! Split along the Python file:
//! - [`operators`]: the operator tables and `OptimizationLevel`
//! - [`value`]: the condition values (`CondValue`, ordered sets)
//! - [`domain`]: the AST itself and the construction/combination methods
//! - [`condition`]: the condition methods needing the ORM field objects
//! - [`optimize`]: the optimization registry and the optimization functions
//! - [`temporal`]: the date/datetime conversions and optimizations
//! - [`query` — see `crate::query`]: `Query`, `TableSQL`, `FieldSQL`
//!
//! The field-dependent parts (field resolution, search methods, predicates
//! and SQL of conditions) are `todo!()` until unit orm-core lands.

use odoo::prelude::*;

use crate::fields::BoxedFieldFuture;
use crate::records::Records;

#[path = "domains/operators.rs"]
pub mod operators;
#[path = "domains/value.rs"]
pub mod value;
#[path = "domains/domain.rs"]
pub mod domain;
#[path = "domains/condition.rs"]
pub mod condition;
#[path = "domains/optimize.rs"]
pub mod optimize;
#[path = "domains/temporal.rs"]
pub mod temporal;
#[path = "domains/sql_token.rs"]
pub mod sql_token;

pub use domain::{
    CustomOptimize, CustomPredicate, CustomSql, Domain, DomainCondition, DomainCustom, DomainPredicate, NaryDomain,
    NaryKind,
};
pub use operators::{
    CONDITION_OPERATORS, INTERNAL_CONDITION_OPERATORS, NEGATIVE_CONDITION_OPERATORS, OptimizationLevel,
    STANDARD_CONDITION_OPERATORS,
};
pub use value::{CondValue, OrderedSet};

impl Domain {
    /// `_as_predicate(records)`: return a predicate function from the domain
    /// (bound to records). The predicate returns whether its argument (a
    /// single record) satisfies the domain. This is used to implement
    /// `Model.filtered_domain`.
    pub fn as_predicate<'a>(&'a self, records: &'a Records) -> BoxedFieldFuture<'a, DomainPredicate> {
        Box::pin(self.as_predicate_inner(records))
    }

    async fn as_predicate_inner(&self, records: &Records) -> OdooResult<DomainPredicate> {
        match self {
            Domain::Bool(value) => {
                let value = *value;
                Ok(std::sync::Arc::new(move |_record| Box::pin(async move { Ok(value) })))
            }
            Domain::Not(not) => {
                let child = not.child.as_predicate(records).await?;
                Ok(std::sync::Arc::new(move |record| {
                    let child = child.clone();
                    Box::pin(async move { child(record).await.map(|keep| !keep) })
                }))
            }
            Domain::Nary(nary) => {
                let mut children = Vec::with_capacity(nary.children.len());
                for child in &nary.children {
                    children.push(child.as_predicate(records).await?);
                }
                if nary.kind == NaryKind::And {
                    Ok(std::sync::Arc::new(move |record| {
                        let children = children.clone();
                        Box::pin(async move {
                            for predicate in &children {
                                // short-circuit on false, like Python's all()
                                if !predicate(record).await? {
                                    return Ok(false);
                                }
                            }
                            Ok(true)
                        })
                    }))
                } else {
                    Ok(std::sync::Arc::new(move |record| {
                        let children = children.clone();
                        Box::pin(async move {
                            for predicate in &children {
                                // short-circuit on true, like Python's any()
                                if predicate(record).await? {
                                    return Ok(true);
                                }
                            }
                            Ok(false)
                        })
                    }))
                }
            }
            Domain::Custom(custom) => match &custom.filtered {
                Some(filtered) => Ok(filtered.clone()),
                None => {
                    // by default, run the SQL query on accessible records:
                    //   query = records._filtered_access('read')._as_query(...)
                    //   query.add_where(self._to_sql(query.table))
                    //   DomainCondition('id', 'any!', query)._as_predicate(records)
                    let _ = custom;
                    todo!("TODO(port): orm/domains.py:806 needs Records._filtered_access/_as_query (unit orm-access/orm-search)")
                }
            },
            Domain::Condition(condition) => condition.as_predicate(records).await,
        }
    }
}
