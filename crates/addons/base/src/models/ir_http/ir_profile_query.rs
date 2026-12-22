//! Port of `odoo/addons/base/models/ir_profile_query.py` (unit base-ir-http).
//!
//! `ir.profile.query` holds the SQL queries of an `ir.profile` result
//! ([`super::ir_profile`]): the query with its placeholders, the formatted
//! query and (on demand) the EXPLAIN ANALYZE plan, run inside a savepoint
//! whose rollback discards the query's writes.

use odoo::prelude::*;
use odoo_orm::prelude::*;

use odoo_tools::sql::{format_query, CursorSqlExt, SQL};

/// `_logger = logging.getLogger(__name__)`.
fn _query_logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.ir_profile_query")
}

/// `ir.profile.query` (a `models.Model`): a profiling query.
pub struct IrProfileQuery;

impl ModelDef for IrProfileQuery {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.profile.query")
            .description("Profiling Query")
            // _log_access = False  # avoid useless foreign key on res_user
            .log_access(false)
            .order("id asc")
            .rec_name("query_preview")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("profile_id", "ir.profile")
                .string("Profile")
                .required(true)
                .ondelete("cascade")
                .index(true),
            FieldDef::float("time")
                .string("Time")
                .help("Time spent executing the query (seconds)")
                .min_display_digits(6),
            FieldDef::text("query")
                .string("Query")
                .readonly(true)
                .help("Query with placeholders, before injecting the parameters"),
            FieldDef::text("full_query")
                .string("Full Query")
                .required(true)
                .prefetch(false)
                .help("Query with its parameters injected, ready to execute"),
            FieldDef::text("query_preview")
                .string("Query Preview")
                .compute("_compute_query_preview"),
            FieldDef::text("formatted_query")
                .string("Formatted Query")
                .compute("_compute_formatted_query"),
            FieldDef::text("plan").string("Query Plan").prefetch(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_query_preview", _compute_query_preview).depends(&["query"]),
            Method::new("_compute_formatted_query", _compute_formatted_query).depends(&["full_query"]),
            Method::new("action_explain_analyse", action_explain_analyse),
            Method::new("_explain_analyse_one", _explain_analyse_one),
        ]
    }
}

/// `odoo.tools.speedscope.shorten`: the Python `repr` of the string,
/// truncated to 150 characters -- the `query_preview`.
fn shorten(value: &Value) -> Value {
    match value {
        Value::Str(s) => Value::Str(odoo_tools::speedscope::shorten(s)),
        // `shorten` is a reprlib `repr`: a false `query` is written as `False`
        other => Value::Str(other.py_repr()),
    }
}

odoo_orm::method! {
    /// `@api.depends('query') _compute_query_preview(self)`.
    async fn _compute_query_preview(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for query in recs.iter() {
            let text = query.get("query").await?;
            query.set("query_preview", shorten(&text)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.depends('full_query') _compute_formatted_query(self)`: the
    /// best-effort formatting of `odoo.tools.sql.format_query`.
    async fn _compute_formatted_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for query in recs.iter() {
            let full_query = query.get("full_query").await?;
            let formatted = format_query(full_query.as_str().unwrap_or_default());
            query.set("formatted_query", formatted).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_explain_analyse(self)`: generate the query plan of every
    /// selected query.
    async fn action_explain_analyse(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for query in recs.iter() {
            query.call("_explain_analyse_one", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_explain_analyse_one(self)`: run `EXPLAIN (ANALYZE, COSTS, VERBOSE,
    /// BUFFERS)` on the full query inside a savepoint whose rollback discards
    /// the query's writes.
    async fn _explain_analyse_one(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        if !recs.env().is_system().await? {
            return Err(OdooError::access("You are not allowed to generate a query plan."));
        }

        _query_logger().info(format!(
            "User #{} is generating query plan for ir.profile.query {}",
            recs.env().uid(),
            recs.ids()[0].as_i64().unwrap_or(0)
        ));
        let full_query = recs.get("full_query").await?;
        let full_query = full_query.as_str().unwrap_or_default().to_string();
        // Refuse stacked statements ("SELECT 1;DROP...;COMMIT") which escape
        // EXPLAIN. Naive on purpose (not aware of string literals or comments).
        let stripped = full_query.trim();
        let stripped = stripped.strip_suffix(';').unwrap_or(stripped);
        if stripped.contains(';') {
            return Err(OdooError::user("This query cannot be explained."));
        }
        // with self.env.cr.savepoint() as savepoint:
        //     query = f'EXPLAIN (ANALYZE, COSTS, VERBOSE, BUFFERS) {self.full_query}'
        //     self.env.cr.execute(query, log_exceptions=False)
        //     plan = '\n'.join(row[0] for row in self.env.cr.fetchall())
        //     savepoint.rollback()  # do not remove: discards the query's writes
        // full_query is raw SQL and really executes: the savepoint
        // rollback below is what makes this safe, don't drop it.
        let cr = recs.env().cr().clone();
        let query = format!("EXPLAIN (ANALYZE, COSTS, VERBOSE, BUFFERS) {full_query}");
        let mut savepoint = cr.savepoint(true).await?;
        let executed = cr.execute_sql(&SQL::new(query)?).await;
        match executed {
            Ok(()) => {
                let rows = cr.fetchall().await?;
                savepoint.rollback().await?; // do not remove: discards the query's writes
                let plan = rows
                    .iter()
                    .map(|row| row[0].to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                recs.sudo(true).set("plan", plan).await?;
                Ok(Ret::None)
            }
            // Not everything can be explained:
            // SAVEPOINT/RELEASE/SET/LOCK/... are in the profile, which EXPLAIN rejects
            // with a psycopg2.errors.SyntaxError.
            Err(OdooError::Sql(_)) => {
                // the failing `with` block rolls the savepoint back (__exit__)
                savepoint.rollback().await?;
                Err(OdooError::user("This query cannot be explained."))
            }
            Err(exc) => {
                savepoint.rollback().await?;
                Err(exc)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    /// A minimal single-threaded executor for the async fixtures (the futures
    /// of these tests never wait on I/O).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        loop {
            match future.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(output) => return output,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    // The `_is_system` of the fixture's res.users: not a system user.
    odoo_orm::method! {
        async fn test_is_internal_false(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (recs, args, kwargs);
            Ok(Ret::Value(Value::from(false)))
        }
    }

    /// Add `method` to the chain of its name (`first`: the most-derived end).
    fn chain_push(chains: &mut Vec<(String, Vec<Method>)>, method: Method, first: bool) {
        if let Some((_, bucket)) = chains.iter_mut().find(|(name, _)| *name == method.name) {
            if first {
                bucket.insert(0, method);
            } else {
                bucket.push(method);
            }
        } else {
            chains.push((method.name.to_string(), vec![method]));
        }
    }

    /// A fixture class composed from a `ModelDef`: its fields and methods,
    /// plus the BaseModel method chains (the field access and dispatch resolve
    /// through them without a database) and the log-access columns.
    fn fixture_class(model: &(impl ModelDef + ?Sized)) -> Arc<odoo_orm::model_class::ModelClass> {
        let meta = model.meta();
        let name = meta.name.clone().expect("fixture model has a _name");
        let log_access = meta.log_access;
        let mut class = odoo_orm::model_class::ModelClass::new(name.clone(), meta);
        let mut fields: Vec<odoo_orm::fields::FieldDef> = Vec::new();
        fields.push(odoo_orm::fields::FieldDef::id());
        if log_access {
            // the log-access columns the composition of a defining class adds
            // (models.py:304-313)
            fields.extend(odoo_orm::model_classes::magic_log_access_fields());
        }
        fields.extend(model.fields());
        for mut field in fields {
            // the composition step of the registry (fields.rs): the field
            // carries its model name (the cache keys are per model)
            let field_name = field.name.clone();
            field.setup_attrs(&name, &field_name);
            class.fields.insert(field.name.clone(), field);
        }
        // the base chains are the last implementations of the MRO; the unit's
        // methods are the most-derived ones
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            chain_push(&mut chains, method, false);
        }
        for method in model.methods() {
            chain_push(&mut chains, method, true);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        Arc::new(class)
    }

    /// A `ir.profile.query` record with the given full query (cache only).
    /// The fixture writes on the superuser null-cursor environment (no access
    /// machinery), then hands the recordset over to an environment with the
    /// requested uid -- the access check of `_explain_analyse_one` reads
    /// `env.is_system()`, i.e. superuser mode or `user._is_system()`.
    fn query_with(full_query: &str, uid: i64) -> Records {
        let mut registry = Registry::init("test_db_ir_profile_query", Vec::new());
        let class = fixture_class(&IrProfileQuery);
        // the access check reads env.user()._is_system()
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        users.methods.insert(
            "_is_system".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_is_system", test_is_internal_false).model()])),
        );
        registry.set_model("ir.profile.query", class.clone());
        registry.set_model("res.users", Arc::new(users));
        let registry = Arc::new(registry);
        let writer = Environment::null_cursor(registry.clone());
        let recs = Records::new(writer, class, vec![Id::Db(1)]);
        block_on(recs.set("full_query", Value::from(full_query))).unwrap();
        if uid == odoo_orm::utils::SUPERUSER_ID {
            recs
        } else {
            let caller = Environment::new(
                odoo::sql_db::Cursor::null("test_db_ir_profile_query"),
                uid,
                Object::new(),
                false,
                registry,
            )
            .unwrap();
            recs.with_env(caller)
        }
    }

    /// `_compute_formatted_query` runs the query through
    /// `odoo.tools.sql.format_query`.
    #[test]
    fn compute_formatted_query() {
        let recs = query_with("SELECT a FROM t WHERE a=1 AND b=2", odoo_orm::utils::SUPERUSER_ID);
        block_on(recs.call("_compute_formatted_query", &[], &Object::new())).unwrap();
        let formatted = block_on(recs.get("formatted_query")).unwrap();
        let expected = format_query("SELECT a FROM t WHERE a=1 AND b=2");
        assert_eq!(formatted.as_str(), Some(expected.as_str()));
        // the formatter splits on the keywords it knows
        assert!(expected.to_uppercase().contains("FROM"), "{expected}");
    }

    /// `_compute_query_preview`: the query's `repr` shortened to 150
    /// characters (`odoo.tools.speedscope.shorten`).
    #[test]
    fn compute_query_preview() {
        let recs = query_with("SELECT a FROM t WHERE a=1 AND b=2", odoo_orm::utils::SUPERUSER_ID);
        block_on(recs.set("query", Value::from("SELECT a FROM t WHERE a=%s"))).unwrap();
        block_on(recs.call("_compute_query_preview", &[], &Object::new())).unwrap();
        let preview = block_on(recs.get("query_preview")).unwrap();
        assert_eq!(preview.as_str(), Some("'SELECT a FROM t WHERE a=%s'"));
        // a false query is repr'd as `False`, a long one is cut to 150 chars
        assert_eq!(shorten(&Value::Bool(false)), Value::Str("False".to_string()));
        let shortened = shorten(&Value::Str("x".repeat(400)));
        let n = shortened.as_str().map(|s| s.chars().count()).unwrap();
        assert_eq!(n, 150, "{shortened:?}");
    }

    /// `_explain_analyse_one` refuses stacked statements (the check runs once
    /// the access check passed, before anything touches the database).
    #[test]
    fn explain_analyse_refuses_stacked_statements() {
        let recs = query_with("SELECT 1;DROP TABLE res_users;COMMIT", odoo_orm::utils::SUPERUSER_ID);
        let err = block_on(recs.call("_explain_analyse_one", &[], &Object::new())).unwrap_err();
        assert!(err.to_string().contains("This query cannot be explained"), "{err}");
    }

    /// `_explain_analyse_one` requires the system user.
    #[test]
    fn explain_analyse_requires_system_user() {
        let recs = query_with("SELECT 1", 2);
        let err = block_on(recs.call("_explain_analyse_one", &[], &Object::new())).unwrap_err();
        assert!(err.to_string().contains("not allowed to generate a query plan"), "{err}");
    }

    /// `action_explain_analyse` forwards to `_explain_analyse_one` per record.
    #[test]
    fn action_explain_analyse_forwards() {
        let recs = query_with("SELECT 1", 2);
        let err = block_on(recs.call("action_explain_analyse", &[], &Object::new())).unwrap_err();
        // the same access error, through the action
        assert!(err.to_string().contains("not allowed to generate a query plan"), "{err}");
    }
}
