//! Port of `odoo/orm/models_transient.py` (unit: orm-registry): the
//! additions of `TransientModel` over `Model` — the vacuum machinery.
//!
//! Python's `TransientModel` is a base class every transient model inherits
//! from; in the port the flags it sets (`_transient = True`) are the
//! [`ModelMeta::transient`] of the model definitions, and the methods below
//! are registered by the models that declare themselves transient (their
//! `ModelDef::methods()` includes [`transient_model_methods`], the port of
//! the class-level method additions).
//!
//! The limits `_transient_max_count` / `_transient_max_hours` are lazy
//! classproperties reading the configuration; the port reads the
//! configuration on every call (`transient_max_count` / `transient_max_hours`).

use odoo::prelude::*;

use odoo_tools::sql::{CursorSqlExt, SQL};

use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::records::Records;

/// The default values for `_transient_vacuum` (models_transient.py:23):
/// `_transient_max_count`, the maximum number of transient records,
/// unlimited if ``0`` (config `osv_memory_count_limit`).
pub fn transient_max_count() -> i64 {
    odoo::config::config().osv_memory_count_limit
}

/// `_transient_max_hours`, the maximum idle lifetime in hours, unlimited if
/// ``0`` (config `transient_age_limit`).
pub fn transient_max_hours() -> f64 {
    odoo::config::config().transient_age_limit
}

/// `GC_UNLINK_LIMIT` (odoo/tools/constants.py:19): how many records the
/// vacuum deletes per pass.
pub const GC_UNLINK_LIMIT: i64 = 100_000;

/// `_transient_vacuum(self)` (models_transient.py:29, `@api.autovacuum`):
/// clean the transient records. This unlinks old records from the transient
/// model tables whenever the `_transient_max_count` or `_transient_max_hours`
/// conditions (if any) are reached.
///
/// Actual cleaning will happen only once every 5 minutes. This means this
/// method can be called frequently (e.g. whenever a new record is created).
///
/// Example with both max_hours and max_count active:
///
/// Suppose max_hours = 0.2 (aka 12 minutes), max_count = 20, there are
/// 55 rows in the table, 10 created/changed in the last 5 minutes, an
/// additional 12 created/changed between 5 and 10 minutes ago, the rest
/// created/changed more than 12 minutes ago.
///
/// - age based vacuum will leave the 22 rows created/changed in the last 12
///   minutes
/// - count based vacuum will wipe out another 12 rows. Not just 2,
///   otherwise each addition would immediately cause the maximum to be
///   reached again.
/// - the 10 rows that have been created/changed the last 5 minutes will NOT
///   be deleted
///
/// The result is `(model_name, has_remaining)`: this method is shared by all
/// transient models, the port returns the model name with the flag telling
/// whether there are more rows to process.
pub async fn _transient_vacuum(recs: &Records) -> OdooResult<(String, bool)> {
    let mut has_remaining = false;
    let max_hours = transient_max_hours();
    if max_hours != 0.0 {
        // Age-based expiration
        has_remaining |= _transient_clean_rows_older_than(recs, (max_hours * 60.0 * 60.0) as i64).await?;
    }
    let max_count = transient_max_count();
    if max_count != 0 {
        // Count-based expiration
        has_remaining |= _transient_clean_old_rows(recs, max_count).await?;
    }
    Ok((recs.model_name().to_string(), has_remaining))
}

/// `_transient_clean_old_rows(self, max_count)` (models_transient.py:66):
/// check how many rows the table has, and clean the ones older than five
/// minutes when the table grew beyond ``max_count``.
pub async fn _transient_clean_old_rows(recs: &Records, max_count: i64) -> OdooResult<bool> {
    // Check how many rows we have in the table
    let cr = recs.env().cr();
    let table = recs.class().table();
    let sql = SQL::format("SELECT count(*) FROM %s", [SQL::identifier(&table)?.into()])?;
    cr.execute_sql(&sql).await?;
    let count = cr
        .fetchone()
        .await?
        .and_then(|row| row.first().and_then(Value::as_i64))
        .unwrap_or(0);
    if count > max_count {
        return _transient_clean_rows_older_than(recs, 300).await;
    }
    Ok(false)
}

/// `_transient_clean_rows_older_than(self, seconds)` (models_transient.py:74):
/// never delete the rows used in the last 5 minutes; search and unlink the
/// older ones, at most [`GC_UNLINK_LIMIT`] per pass.
pub async fn _transient_clean_rows_older_than(recs: &Records, seconds: i64) -> OdooResult<bool> {
    // Never delete rows used in last 5 minutes
    let seconds = seconds.max(300);
    let now = recs.env().cr().now().await?;
    let limit = now - odoo::TimeDelta::from_seconds(seconds).to_chrono();
    let domain = Value::from_vec([Value::from_vec([
        Value::from("write_date"),
        Value::from("<"),
        Value::from(limit),
    ])]);
    let kwargs = vals! {"limit": GC_UNLINK_LIMIT};
    let records = recs.sudo(true).call("search", &[domain], &kwargs).await?;
    let records = match records {
        Ret::Records(records) => records,
        Ret::Value(ids) => {
            let ids = ids
                .as_array()
                .map(|items| items.iter().filter_map(Value::as_i64).map(Id::Db).collect::<Vec<_>>())
                .unwrap_or_default();
            recs.browse(ids)
        }
        Ret::None => recs.browse(()),
    };
    let len = records.len();
    records.call("unlink", &[], &Object::new()).await?;
    Ok(len as i64 == GC_UNLINK_LIMIT)
}

/// The methods `TransientModel` adds to every transient model
/// (models_transient.py:29). The models that declare themselves transient
/// include them in their `ModelDef::methods()`, like a Python class inheriting
/// from `TransientModel` inherits them.
pub fn transient_model_methods() -> Vec<Method> {
    vec![Method::new("_transient_vacuum", _transient_vacuum_).autovacuum(false)]
}

crate::method! {
    /// `_transient_vacuum(self)` (models_transient.py:29), the registered
    /// form: the autovacuum job calls it, the result is
    /// `[model_name, has_remaining]`.
    pub async fn _transient_vacuum_(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let (name, has_remaining) = _transient_vacuum(recs).await?;
        Ok(Ret::Value(v!([name, has_remaining])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::ModelDef;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use indexmap::IndexMap;
    use std::sync::Arc;

    /// A transient model fixture.
    struct Wizard;
    impl ModelDef for Wizard {
        fn module(&self) -> &'static str {
            "test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("test.wizard").description("Wizard").transient()
        }
    }

    #[test]
    fn test_transient_limits_read_the_configuration() {
        // the lazy classproperties read the configuration on every call
        let config = odoo::config::config();
        assert_eq!(transient_max_count(), config.osv_memory_count_limit);
        assert_eq!(transient_max_hours(), config.transient_age_limit);
    }

    #[test]
    fn test_gc_unlink_limit() {
        assert_eq!(GC_UNLINK_LIMIT, 100_000);
    }

    /// A transient model composed through the registry carries the vacuum
    /// method when the definition lists it.
    #[test]
    fn test_transient_model_methods_compose() {
        let mut registry = crate::registry::Registry::init("test_db", Vec::new());
        // the port of `class Wizard(TransientModel)`: the flags from the meta,
        // the methods from the TransientModel additions
        let mut class = ModelClass::new("test.wizard", Wizard.meta());
        let mut chains: IndexMap<String, Vec<Method>> = IndexMap::new();
        for method in transient_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("test.wizard", Arc::new(class));
        let class = registry.get("test.wizard").unwrap();
        assert!(class.is_transient());
        let chain = class.method_chain("_transient_vacuum").expect("vacuum registered");
        assert_eq!(chain.len(), 1);
        assert!(chain.get(0).unwrap().flags.autovacuum);
    }
}
