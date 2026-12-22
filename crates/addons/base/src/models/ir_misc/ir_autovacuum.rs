//! Port of `odoo/addons/base/models/ir_autovacuum.py` (unit base-ir-misc).

use std::collections::VecDeque;

use odoo::prelude::*;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

/// `is_autovacuum(func)` (ir_autovacuum.py:17): return whether ``func`` is an
/// autovacuum method. Python tests the `_autovacuum` attribute set by
/// `@api.autovacuum`; the port reads the flag carried by
/// [`odoo_orm::decorators::MethodFlags`].
fn is_autovacuum(method: &Method) -> bool {
    method.flags.autovacuum
}

// ---------------------------------------------------------------------------
// IrAutovacuum (ir_autovacuum.py:22-75)
// ---------------------------------------------------------------------------

/// `ir.autovacuum` (an `AbstractModel`): helper model to the
/// `@api.autovacuum` method decorator.
pub struct IrAutovacuum;

impl ModelDef for IrAutovacuum {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.autovacuum").description("Automatic Vacuum").abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_run_vacuum_cleaner", _run_vacuum_cleaner),
            Method::new("_gc_orm_signaling", _gc_orm_signaling).autovacuum(true),
        ]
    }
}

method! {
    /// `_run_vacuum_cleaner(self)` (ir_autovacuum.py:27): perform a complete
    /// database cleanup by safely calling every ``@api.autovacuum`` decorated
    /// method.
    async fn _run_vacuum_cleaner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if !recs.env().is_admin().await? || !recs.env().context().get("cron_id").map_or(false, Value::is_truthy) {
            return Err(OdooError::access_denied());
        }

        // Python: inspect.getmembers(model.__class__, is_autovacuum) -- one
        // entry per method name, resolved through the MRO (the most-derived
        // implementation is the first of the port's method chains).
        let mut all_methods: Vec<(String, &'static str)> = Vec::new();
        for (model_name, class) in recs.env().registry().models.iter() {
            for (_attr, chain) in class.methods.iter() {
                if let Some(method) = chain.get(0).filter(|method| is_autovacuum(method)) {
                    all_methods.push((model_name.clone(), method.name));
                }
            }
        }
        // shuffle methods at each run, prevents one blocking method from always
        // starving the following ones
        use rand::seq::SliceRandom as _;
        all_methods.shuffle(&mut rand::rng());
        let mut queue: VecDeque<(String, &'static str)> = all_methods.into();
        while let Some((model, attr)) = queue.pop_back() {
            log::debug!(target: "odoo.addons.base.models.ir_autovacuum", "Calling {}.{}()", model, attr);
            let start_time = std::time::Instant::now();
            let result = recs.env().model(&model).call(attr, &[], &Object::new()).await;
            match result {
                Ok(result) => {
                    recs.model("ir.cron").call("_commit_progress", &[], &Object::new()).await?;
                    if let Ret::Value(Value::Tuple(items)) = &result {
                        if items.len() == 2 {
                            let func_done = &items[0];
                            let func_remaining = &items[1];
                            log::debug!(
                                target: "odoo.addons.base.models.ir_autovacuum",
                                "{}.{}  vacuumed {} records, remaining {}",
                                model,
                                attr,
                                func_done.py_repr(),
                                func_remaining.py_repr(),
                            );
                            if func_remaining.is_truthy() {
                                queue.push_front((model.clone(), attr));
                            }
                        }
                    }
                    log::debug!(
                        target: "odoo.addons.base.models.ir_autovacuum",
                        "{}.{}  took {:.2}s",
                        model,
                        attr,
                        start_time.elapsed().as_secs_f64(),
                    );
                }
                Err(err) => {
                    // Python: _logger.exception -- the error carries its message
                    log::error!(target: "odoo.addons.base.models.ir_autovacuum", "Failed {}.{}(): {err}", model, attr);
                    recs.model("ir.cron").call("_rollback_progress", &[], &Object::new()).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_gc_orm_signaling(self)` (ir_autovacuum.py:65): keep the signaling
    /// tables small -- the last 10 entries for each signal, and all entries
    /// from the last hour.
    async fn _gc_orm_signaling(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for signal in std::iter::once("registry").chain(odoo_orm::registry::_CACHES_BY_KEY.keys().copied()) {
            let table = format!("orm_signaling_{signal}");
            let sql = SQL::format(
                "DELETE FROM %s WHERE id < (SELECT max(id)-9 FROM %s) AND date < NOW() - interval '1 hours'",
                [SqlArg::Sql(SQL::identifier(&table)?), SqlArg::Sql(SQL::identifier(&table)?)],
            )?;
            recs.env().cr().execute_sql(&sql).await?;
        }
        Ok(Ret::None)
    }
}
