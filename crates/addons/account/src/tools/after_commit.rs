//! Port of `odoo/addons/account/tools/after_commit.py` (unit
//! account-tools-after_commit): postpone the call of a model method until
//! the current transaction is committed.
//!
//! Python wraps a model method with the `after_commit` decorator; in this
//! port the wrapped method body calls [`after_commit`] instead, giving it
//! the bound records, the call arguments and the work to run as a closure —
//! the same control flow: when committing is allowed the closure is
//! scheduled on `cr.postcommit` and runs after the commit in a fresh cursor
//! of the registry (the records are rebound to it); otherwise it runs
//! immediately on the caller's environment. Errors of the post-commit run
//! are logged, not raised, as the transaction that triggered the call is
//! already committed.
//!
//! Deviations are listed in the status file
//! (`porting/status/account-tools-after_commit.md`).

use std::future::Future;
use std::sync::Arc;

// every ported file starts with the prelude; this file uses `Value`,
// `Object` and `OdooResult` from it
#[allow(unused_imports)]
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

/// `after_commit(func)` (after_commit.py:9): decorator postponing the call
/// of a model method until the current transaction is committed.
///
/// This is useful when the method has side effects outside of the database
/// (e.g. sending an invoice to the government), to make sure the records it
/// works on are correctly stored in the database first. The method is called
/// in a new cursor, with the records it is bound to rebound to it. Errors
/// are logged, not raised, as the transaction that triggered the call is
/// already committed. If committing is not allowed (e.g. during tests), the
/// method is called directly.
///
/// `self_` is the recordset the wrapped method is bound to (`self`), `args`
/// and `kwargs` its call arguments (`*args, **kwargs`), and `func` the
/// method body — called as `func(self, args, kwargs)` either immediately
/// (commit not allowed) or from the post-commit hook with `self` rebound to
/// a fresh cursor of the registry.
pub async fn after_commit<F, Fut>(self_: &Records, args: &[Value], kwargs: &Object, func: F) -> OdooResult<()>
where
    F: FnOnce(Records, Vec<Value>, Object) -> Fut + Send + 'static,
    Fut: Future<Output = OdooResult<()>> + Send + 'static,
{
    // `if self.env['account.move']._can_commit():` — the flag is the
    // `_can_commit` static method of account.move (account_move.py:8412,
    // `not modules.module.current_test`).
    let can_commit = match self_.env().model("account.move").call("_can_commit", &[], &Object::new()).await? {
        Ret::Value(value) => value.is_truthy(),
        Ret::Records(records) => !records.is_empty(),
        Ret::None => false,
    };

    if !can_commit {
        // `func(self, *args, **kwargs)` — errors propagate: the caller is
        // still inside its own transaction.
        return func(self_.clone(), args.to_vec(), kwargs.clone()).await;
    }

    // `@self.env.cr.postcommit.add def called_after(): ...`
    let registry = self_.env().registry().clone();
    let uid = self_.env().uid();
    let su = self_.env().su();
    let context = self_.env().context().clone();
    let postcommit = self_.env().cr().postcommit.clone();
    let self_ = self_.clone();
    let args = args.to_vec();
    let kwargs = kwargs.clone();
    postcommit.add(move || {
        Box::pin(async move {
            // `with self.env.registry.cursor() as cr:` — a fresh cursor,
            // committed when the body succeeded (the Python context manager
            // commits/rolls back and closes on exit). The Python try/except
            // wraps the whole `with` block, cursor opening included.
            let result = async {
                registry
                    .cursor(false)
                    .await?
                    .autoclose(|cr| async move {
                        // `with_cr(self)`: the records are rebound to the new
                        // cursor; the `Value` arguments are plain data in this
                        // port and cannot hold a recordset, so there is nothing
                        // else to rebind.
                        let env = Environment::new(cr, uid, context, su, registry.clone())?;
                        func(self_.with_env(env), args, kwargs).await
                    })
                    .await
            }
            .await;
            // `except Exception: _logger.exception(...)`
            if let Err(err) = result {
                odoo::logging::Logger::new("odoo.addons.account.tools.after_commit").error(format!(
                    "Error in post-commit call of {}: {err}",
                    std::any::type_name::<F>()
                ));
            }
            Ok(())
        })
    });
    Ok(())
}

/// The model classes of this file (empty: this module only provides free
/// functions).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests: the calling times of the two branches, on a null cursor (every
// statement succeeds without a database). The post-commit hook needs a real
// registry cursor, so its happy path is `#[ignore]`d; the swallowed-error
// path (the new cursor cannot be opened) is exercised without one.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Mutex;

    use odoo::sql_db::Cursor;
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::{BoxedMethod, Method, MethodCtx};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// `_can_commit` returning True (after_commit.py:8412 with
    /// `current_test = False`).
    fn can_commit_true<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx) -> BoxedMethod<'a> {
        Box::pin(async { Ok(Ret::Value(Value::from(true))) })
    }

    /// `_can_commit` returning False (during tests).
    fn can_commit_false<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx) -> BoxedMethod<'a> {
        Box::pin(async { Ok(Ret::Value(Value::from(false))) })
    }

    /// An `account.move` class with only `_can_commit` registered.
    fn move_class(can_commit: bool) -> ModelClass {
        let mut class = ModelClass::new("account.move", ModelMeta::new("account.move"));
        let method = if can_commit { can_commit_true } else { can_commit_false };
        class
            .methods
            .insert("_can_commit".to_string(), Arc::new(MethodChain::from_methods(vec![Method::new("_can_commit", method)])));
        class
    }

    /// A superuser environment on a null cursor, with `account.move` (and
    /// its `_can_commit`) registered on a registry for `db_name` (the
    /// post-commit hook opens a cursor on that registry's database).
    fn test_env(can_commit: bool, db_name: &str) -> Environment {
        let mut registry = Registry::init(db_name, Vec::new());
        registry.set_model("account.move", Arc::new(move_class(can_commit)));
        Environment::new(Cursor::null(db_name), odoo::init::SUPERUSER_ID, Object::new(), true, Arc::new(registry))
            .expect("environment")
    }

    /// The records the wrapped method is bound to.
    fn bound_moves(env: &Environment) -> Records {
        env.model("account.move").browse(vec![Id::Db(1)])
    }

    /// When committing is not allowed, the method is called directly, on
    /// the caller's environment, with the arguments passed through
    /// (after_commit.py:38).
    #[tokio::test]
    async fn cannot_commit_calls_the_method_directly() {
        let env = test_env(false, "test_db");
        let recs = bound_moves(&env);
        let calls = Arc::new(Mutex::new(Vec::<(String, Vec<Value>)>::new()));
        let seen = calls.clone();
        let result = after_commit(&recs, &[v!(7), v!("x")], &Object::new(), move |self_, args, _kwargs| {
            let seen = seen.clone();
            async move {
                seen.lock().unwrap().push((self_.model_name().to_string(), args));
                Ok(())
            }
        })
        .await;
        assert!(result.is_ok(), "errors propagate like in Python");
        assert_eq!(calls.lock().unwrap().as_slice(), [("account.move".to_string(), vec![v!(7), v!("x")])]);
        // nothing was scheduled on the cursor
        assert!(recs.env().cr().postcommit.is_empty());
    }

    /// When committing is not allowed, an error of the method propagates to
    /// the caller (there is no try/except on that branch in the Python).
    #[tokio::test]
    async fn cannot_commit_propagates_errors() {
        let env = test_env(false, "test_db");
        let recs = bound_moves(&env);
        let result = after_commit(&recs, &[], &Object::new(), |_self_, _args, _kwargs| async {
            Err(OdooError::internal("boom"))
        })
        .await;
        assert!(result.is_err());
    }

    /// When committing is allowed, the call is postponed to the post-commit
    /// hooks; it is not made right away. Running the hooks without a
    /// database (the fresh `registry.cursor()` cannot be opened) logs the
    /// error and swallows it, like the Python `except Exception`
    /// (after_commit.py:35-36).
    #[tokio::test]
    async fn can_commit_defers_to_postcommit_and_swallows_errors() {
        // a URI as the registry's database name makes `db_connect` refuse it
        // right away ("URI connections not allowed"), so the post-commit
        // hook fails to open its fresh cursor deterministically, without any
        // network access
        let env = test_env(true, "postgresql://localhost/test");
        let recs = bound_moves(&env);
        let calls = Arc::new(Mutex::new(0usize));
        let seen = calls.clone();
        let result = after_commit(&recs, &[], &Object::new(), move |_self_, _args, _kwargs| {
            let seen = seen.clone();
            async move {
                *seen.lock().unwrap() += 1;
                Ok(())
            }
        })
        .await;
        assert!(result.is_ok());
        // not called yet, but scheduled
        assert_eq!(*calls.lock().unwrap(), 0);
        assert!(!recs.env().cr().postcommit.is_empty());
        // the hooks run after the commit and never raise
        recs.env().cr().postcommit.run().await.expect("the post-commit hooks never raise");
        assert!(recs.env().cr().postcommit.is_empty());
        // the fresh cursor could not be opened: the error was logged, not
        // raised, and the method never ran
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    /// The happy path of the post-commit hook: the method runs once, after
    /// the commit, on a fresh cursor of the registry (its environment is not
    /// the caller's one). Requires a PostgreSQL database named `test_db`.
    #[tokio::test]
    #[ignore = "needs PostgreSQL"]
    async fn postcommit_runs_with_a_fresh_cursor() {
        let env = test_env(true, "test_db");
        let recs = bound_moves(&env);
        let calls = Arc::new(Mutex::new(0usize));
        let same_env = Arc::new(Mutex::new(None));
        let seen = calls.clone();
        let bound = same_env.clone();
        let caller_env = recs.env().clone();
        after_commit(&recs, &[], &Object::new(), move |self_, _args, _kwargs| {
            let seen = seen.clone();
            let bound = bound.clone();
            async move {
                *seen.lock().unwrap() += 1;
                // the records are rebound to the fresh cursor's environment
                *bound.lock().unwrap() = Some(Environment::ptr_eq(self_.env(), &caller_env));
                Ok(())
            }
        })
        .await
        .expect("scheduling");
        recs.env().cr().postcommit.run().await.expect("run the hooks");
        assert_eq!(*calls.lock().unwrap(), 1);
        assert_eq!(*same_env.lock().unwrap(), Some(false));
    }

    /// The file defines no model: `defs()` stays empty.
    #[test]
    fn test_defs_is_empty() {
        assert!(defs().is_empty());
    }
}
