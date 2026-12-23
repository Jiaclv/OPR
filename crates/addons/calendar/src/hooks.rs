//! Port of `odoo/addons/calendar/__init__.py` (unit calendar-hooks): the
//! lifecycle hook its manifest names —
//! `post_init_hook: 'initialize_primary_calendars'` (the `from odoo.tools
//! import split_every` and the `from . import controllers/models/wizard` of
//! the Python file are provided by the crate: `odoo-tools` and the `lib.rs`
//! submodules; the Python import of `split_every` is unused by the hook).

use odoo::prelude::*;

use odoo_orm::addon::AddonHooks;
use odoo_orm::method::{BoxedMethod, Ret};
use odoo_orm::records::Records;

/// The lifecycle hooks the manifest of the addon names (`None` where it names
/// none): calendar names `post_init_hook: 'initialize_primary_calendars'` and
/// no pre-init or uninstall hook.
pub fn hooks() -> AddonHooks {
    AddonHooks {
        pre_init: None,
        post_init: Some(initialize_primary_calendars),
        uninstall: None,
    }
}

/// `initialize_primary_calendars(env)` (calendar/__init__.py:9): create a
/// primary calendar for each user, in batches, committing after each one.
///
/// Python receives the `Environment`; the port passes an empty recordset
/// carrying the environment of the loading (`recs.env`).
pub fn initialize_primary_calendars<'a>(env: &'a Records) -> BoxedMethod<'a> {
    Box::pin(async move {
        let env = env.env();
        const BATCH_SIZE: i64 = 10000;
        let mut previous_last_user: Option<Records> = None;
        loop {
            // Do not use offset, as each committed batch reduces the number of
            // users to process: ('is_primary', '=', True) will exclude users we
            // already processed in a previous batch
            let user_chunk = env
                .model("res.users")
                .with_context(vals! {"active_test": false})
                .search(
                    &v!([
                        v!(["calendar_user_ids", "not any", v!([v!(["is_primary", "=", true])])]),
                        v!(["share", "=", false]),
                    ]),
                    0,
                    Some(BATCH_SIZE),
                    Some("id asc"),
                )
                .await?;

            if user_chunk.is_empty() {
                // failsafe in case we're failing to generate calendars
                break;
            }
            // Python: `user_chunk[-1]`
            let last_user = user_chunk.browse(user_chunk.ids()[user_chunk.len() - 1].clone());
            if previous_last_user.as_ref() == Some(&last_user) {
                // failsafe in case we're failing to generate calendars
                break;
            }

            previous_last_user = Some(last_user);
            user_chunk.call("_generate_primary_calendar", &[], &Object::new()).await?;
            env.cr().commit().await?;
        }
        Ok(Ret::None)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use odoo_orm::environments::Environment;
    use odoo_orm::method::{Method, MethodCtx};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::*;

    /// What the `res.users` fakes observed, per test database (each test
    /// registers its entry under its own db name, so the tests can run in
    /// parallel).
    static FIXTURES: Mutex<Vec<(String, UsersFixture)>> = Mutex::new(Vec::new());

    #[derive(Clone, Default)]
    struct UsersFixture {
        /// The ids each fake `_search` returns, in call order.
        batches: Vec<Vec<i64>>,
        /// The kwargs of each fake `_search` call.
        searches: Vec<Object>,
        /// The context of the recordset each `_search` ran on.
        contexts: Vec<Object>,
        /// The ids of each `_generate_primary_calendar` recordset.
        generated: Vec<Vec<i64>>,
    }

    fn fixture_of(db: &str) -> UsersFixture {
        FIXTURES
            .lock()
            .unwrap()
            .iter()
            .find(|(name, _)| name == db)
            .map(|(_, fixture)| fixture.clone())
            .expect("the test registered its fixture")
    }

    /// The `_search` of the fixture: the search never reaches SQL, it returns
    /// the next queued batch of ids (an empty queue is an empty batch), as a
    /// memoized `Query` token like every `_search` override (contract §11).
    fn users_search<'a>(
        recs: &'a Records,
        _args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move {
            let db = recs.env().cr().dbname().to_string();
            let batch = {
                let mut fixtures = FIXTURES.lock().unwrap();
                let fixture = fixtures
                    .iter_mut()
                    .find(|(name, _)| *name == db)
                    .map(|(_, fixture)| fixture)
                    .expect("the test registered its fixture");
                fixture.searches.push(kwargs.clone());
                fixture.contexts.push(recs.env().context().clone());
                if fixture.batches.is_empty() {
                    Vec::new()
                } else {
                    fixture.batches.remove(0)
                }
            };
            let query = recs.browse(batch)._as_query(true)?;
            Ok(Ret::Value(query.to_token()))
        })
    }

    /// `_generate_primary_calendar(self)` (calendar/models/res_users.py:44),
    /// recording the ids of each call.
    fn fake_generate_primary_calendar<'a>(
        recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move {
            let db = recs.env().cr().dbname().to_string();
            let ids = recs.int_ids()?;
            let mut fixtures = FIXTURES.lock().unwrap();
            let fixture = fixtures
                .iter_mut()
                .find(|(name, _)| *name == db)
                .map(|(_, fixture)| fixture)
                .expect("the test registered its fixture");
            fixture.generated.push(ids);
            Ok(Ret::None)
        })
    }

    /// A registry with the fake `res.users`, on a null cursor: the hook flow
    /// runs without a database (`batches` = what each search returns).
    fn fixture(db: &'static str, batches: Vec<Vec<i64>>) -> Records {
        FIXTURES.lock().unwrap().push((
            db.to_string(),
            UsersFixture {
                batches,
                ..Default::default()
            },
        ));
        let mut registry = Registry::init(db, Vec::new());
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        // a `_search` override: the batched search of the hook goes through it
        users.methods.insert(
            "_search".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_search", users_search)])),
        );
        users.methods.insert(
            "_generate_primary_calendar".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_generate_primary_calendar",
                fake_generate_primary_calendar,
            )])),
        );
        registry.set_model("res.users", Arc::new(users));
        let env = Environment::null_cursor(Arc::new(registry));
        env.model("res.users")
    }

    #[test]
    fn test_manifest_names_post_init_only() {
        let hooks = hooks();
        assert!(hooks.post_init.is_some());
        assert!(hooks.pre_init.is_none());
        assert!(hooks.uninstall.is_none());
    }

    #[tokio::test]
    async fn test_initialize_primary_calendars_batch_after_batch() {
        // three batches; the last one repeats the last user of the previous
        // batch (the failsafe of the Python loop) and stops the loop
        let carrier = fixture("calendar_hooks_db1", vec![vec![1, 2, 3], vec![4, 5], vec![5]]);
        let hook = hooks().post_init.expect("the manifest names post_init_hook");
        hook(&carrier).await.unwrap();

        let fixture = fixture_of("calendar_hooks_db1");
        assert_eq!(fixture.generated, vec![vec![1, 2, 3], vec![4, 5]]);
        // three searches, each with the shape of the Python call
        assert_eq!(fixture.searches.len(), 3);
        let domain = v!([
            v!(["calendar_user_ids", "not any", v!([v!(["is_primary", "=", true])])]),
            v!(["share", "=", false]),
        ]);
        for (search, context) in fixture.searches.iter().zip(&fixture.contexts) {
            assert_eq!(search.get("domain"), Some(&domain));
            assert_eq!(search.get("limit").and_then(Value::as_i64), Some(10000));
            assert_eq!(search.get("offset").and_then(Value::as_i64), Some(0));
            assert_eq!(search.get("order").and_then(Value::as_str), Some("id asc"));
            // `with_context(active_test=False)`
            assert_eq!(context.get("active_test").map(Value::is_truthy), Some(false));
        }
    }

    #[tokio::test]
    async fn test_initialize_primary_calendars_without_users() {
        // the first search returns no user: the loop stops at once
        let carrier = fixture("calendar_hooks_db2", vec![Vec::new()]);
        let hook = hooks().post_init.expect("the manifest names post_init_hook");
        hook(&carrier).await.unwrap();

        let fixture = fixture_of("calendar_hooks_db2");
        assert_eq!(fixture.generated.len(), 0);
        assert_eq!(fixture.searches.len(), 1);
    }
}
