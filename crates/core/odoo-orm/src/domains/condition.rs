//! The condition-specific methods of `odoo/orm/domains.py` (unit:
//! orm-domain): `DomainCondition._optimize_step`, `__get_field` / `_field`,
//! `_optimize_field_search_method`, `_as_predicate` and `_to_sql`.
//!
//! All of those need the ORM field objects (`crate::fields::FieldDef`) and
//! the recordsets (`crate::records::Records`) of unit orm-core; each carries
//! a `todo!()` at the first field/record access, with the Python flow kept in
//! the doc comments for the continuation.

use odoo::prelude::*;
use odoo_tools::sql::SQL;

use super::domain::{Domain, DomainCondition, DomainPredicate};
use super::operators::{OptimizationLevel, STANDARD_CONDITION_OPERATORS};
use super::optimize::{condition_field_name, condition_field_type, registered_optimizations};
use crate::query::{ModelRef, TableSQL};

/// The resolved field of a condition (`Field`): placeholder — unit orm-core's
/// `crate::fields::FieldDef` replaces it.
#[derive(Clone, Copy, Debug)]
pub struct FieldRef;

impl DomainCondition {
    /// `__get_field`: get the field of the expression, or raise an exception.
    /// Returns the field and the property name (`parse_field_expr`).
    pub(crate) fn get_field(&self, model: &ModelRef) -> OdooResult<(FieldRef, String)> {
        // Python:
        //   field_name, property_name = parse_field_expr(self.field_expr)
        //   field = model._fields[field_name]  (or _raise "Invalid field ...")
        //   self._field_instance = field   (cache)
        let _ = model;
        todo!("TODO(port): orm/domains.py:963 needs ModelRef._fields (unit orm-core)")
    }

    /// `_field`: cached Field instance for the expression.
    pub(crate) fn field(&self, model: &ModelRef) -> OdooResult<FieldRef> {
        // Python: cached; re-resolves when the model's field changed
        let (field, _property_name) = self.get_field(model)?;
        Ok(field)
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
    pub(crate) fn optimize_step(&self, model: ModelRef, level: OptimizationLevel) -> OdooResult<Domain> {
        debug_assert!(
            level == self.opt_level.next_level(),
            "Trying to skip optimization level after {}",
            self.opt_level.name()
        );

        if level == OptimizationLevel::Basic {
            // optimize path:
            //   field, property_name = self.__get_field(model)
            //   if property_name and field.relational:
            //       sub_domain = DomainCondition(property_name, self.operator, self.value)
            //       return DomainCondition(field.name, 'any', sub_domain)
            let _ = self.get_field(&model)?;
            todo!("TODO(port): orm/domains.py:991 needs FieldDef.relational/name (unit orm-core)")
        }
        let _field = self.field(&model)?;

        if level == OptimizationLevel::Full {
            // resolve inherited fields:
            //   if field.inherited:
            //       parent_fname = field.related.split('.')[0]
            //       return DomainCondition(parent_fname, 'any', same condition)
            // handle searchable fields:
            //   if field.search and field.name == self.field_expr:
            //       boolean tautology first, then self._optimize_field_search_method(model)
            //       if domain != self: return domain
            // if not field.store and not field.compute_sql:
            //       self._raise("Field has no SQL representation because it is not stored")
            todo!("TODO(port): orm/domains.py:1002 needs FieldDef.inherited/search/store (unit orm-core)")
        }

        // apply optimizations of the level for operator and type
        let optimizations = registered_optimizations(level, self.operator.as_str());
        for opt in optimizations {
            let domain = opt(self, &model)?;
            if domain != Domain::Condition(self.clone()) {
                return Ok(domain);
            }
        }
        let field_type = condition_field_type(self, &model)?;
        for opt in registered_optimizations(level, field_type) {
            let domain = opt(self, &model)?;
            if domain != Domain::Condition(self.clone()) {
                return Ok(domain);
            }
        }

        // final checks
        if !STANDARD_CONDITION_OPERATORS.contains(self.operator.as_str()) && level == OptimizationLevel::Full {
            return Err(self._raise("Not standard operator left"));
        }

        Ok(Domain::Condition(self.clone()))
    }

    /// `_optimize_field_search_method`: use the `Field.search` function of
    /// the field (access checks, comodel searches for `any` domains, the
    /// `determine_domain` fallbacks and the `'='`/`'!='`/`'any!'`
    /// compatibility paths). Called by [`Self::optimize_step`] at the FULL
    /// level once the field definitions are available (orm-core).
    #[allow(dead_code)]
    pub(crate) fn optimize_field_search_method(&self, model: &ModelRef) -> OdooResult<Domain> {
        let _ = condition_field_name(self, model)?;
        todo!("TODO(port): orm/domains.py:1041 needs FieldDef.search/determine_domain and ModelRef.env (unit orm-core)")
    }

    /// `_as_predicate`: return a predicate function from the domain (bound to
    /// records). The predicate returns whether its argument (a single record)
    /// satisfies the domain. This is used to implement
    /// `Model.filtered_domain`.
    pub(crate) fn as_predicate(&self, records: &ModelRef) -> OdooResult<DomainPredicate> {
        let _ = records;
        // Python: empty records -> falsy; optimize to DYNAMIC_VALUES first;
        // child_of/parent_of -> FULL; SQL/Query values -> 'in' ids; then
        // field.filter_function(records, field_expr, positive_operator, value).
        todo!("TODO(port): orm/domains.py:1119 needs crate::records::Records and FieldDef.filter_function (unit orm-core)")
    }

    /// `_to_sql`: build the SQL of the condition. The domain should be
    /// optimized first.
    pub(crate) fn to_sql(&self, table: &TableSQL) -> OdooResult<SQL> {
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
        // Python: model = table._model; field = self._field(model)
        //         model.check_field_access(field, 'read')
        //         return field.condition_to_sql(table, field_expr, operator, value)
        let _ = table;
        let _ = condition_field_type(self, &ModelRef)?;
        todo!("TODO(port): orm/domains.py:1181 needs ModelRef.check_field_access and FieldDef.condition_to_sql (unit orm-core)")
    }
}

/// The field lookups the optimizations need (`FieldDef` accessors) — all
/// `todo!()` until unit orm-core lands.
pub(super) mod condition_orm {
    use super::*;

    /// `condition._field(model).relational`.
    pub(in crate::domains) fn field_is_relational(_condition: &DomainCondition, _model: &ModelRef) -> OdooResult<bool> {
        todo!("TODO(port): orm/domains.py:1504 needs FieldDef.relational (unit orm-core)")
    }

    /// `condition._field(model).falsy_value is None`.
    pub(in crate::domains) fn field_falsy_is_none(_condition: &DomainCondition, _model: &ModelRef) -> OdooResult<bool> {
        todo!("TODO(port): orm/domains.py:905 needs FieldDef.falsy_value (unit orm-core)")
    }
}
