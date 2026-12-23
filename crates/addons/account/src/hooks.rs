//! Port of `odoo/addons/account/__init__.py` (unit account-hooks): the
//! lifecycle hook its manifest names — `post_init_hook: '_account_post_init'`
//! — with its helpers `_set_fiscal_country` and
//! `_create_batch_payment_sequence` (the `from . import controllers/models/
//! demo/wizard/report/tools` at the end of the Python file are the `lib.rs`
//! submodules of this crate).

use odoo::prelude::*;

use odoo_orm::addon::AddonHooks;
use odoo_orm::environments::Environment;
use odoo_orm::method::{BoxedMethod, Ret};
use odoo_orm::records::Records;

/// The lifecycle hooks the manifest of the addon names (`None` where it names
/// none): account names `post_init_hook: '_account_post_init'` and no
/// pre-init or uninstall hook.
pub fn hooks() -> AddonHooks {
    AddonHooks {
        pre_init: None,
        post_init: Some(_account_post_init),
        uninstall: None,
    }
}

/// `_set_fiscal_country(env)` (account/__init__.py:4): set the fiscal country
/// on the existing companies. The field is an editable computed field — the
/// ORM does not compute it on existing records when the module is installed,
/// so this makes sure existing records get a value for it if needed.
async fn _set_fiscal_country(env: &Environment) -> OdooResult<()> {
    env.model("res.company")
        .search(&v!([]), 0, None, None)
        .await?
        .call("_compute_account_tax_fiscal_country", &[], &Object::new())
        .await?;
    Ok(())
}

/// `_create_batch_payment_sequence(env)` (account/__init__.py:13): create a
/// Batch Payment Number Sequence for every company that does not have one yet
/// — the companies that existed before the ``account`` module was installed.
async fn _create_batch_payment_sequence(env: &Environment) -> OdooResult<()> {
    let to_create_seqs = env
        .model("res.company")
        .search(&v!([v!(["batch_payment_sequence_id", "=", false])]), 0, None, None)
        .await?;
    to_create_seqs
        .call("_create_batch_payment_sequence", &[], &Object::new())
        .await?;
    Ok(())
}

/// `_account_post_init(env)` (account/__init__.py:22), the `post_init_hook`.
///
/// Python receives the `Environment`; the port passes an empty recordset
/// carrying the environment of the loading (`recs.env`).
pub fn _account_post_init<'a>(recs: &'a Records) -> BoxedMethod<'a> {
    Box::pin(async move {
        let env = recs.env();
        _set_fiscal_country(env).await?;
        _create_batch_payment_sequence(env).await?;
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

    /// What the `res.company` fakes observed, per test database (each test
    /// registers its entry under its own db name, so the tests can run in
    /// parallel).
    static FIXTURES: Mutex<Vec<(String, CompaniesFixture)>> = Mutex::new(Vec::new());

    #[derive(Clone, Default)]
    struct CompaniesFixture {
        /// The ids each fake `_search` returns, in call order.
        batches: Vec<Vec<i64>>,
        /// The kwargs of each fake `_search` call.
        searches: Vec<Object>,
        /// The model methods the hook called, in order.
        calls: Vec<&'static str>,
        /// The ids of each `_compute_account_tax_fiscal_country` recordset.
        fiscal_country_ids: Vec<Vec<i64>>,
        /// The ids of each `_create_batch_payment_sequence` recordset.
        batch_payment_ids: Vec<Vec<i64>>,
    }

    fn fixture_of(db: &str) -> CompaniesFixture {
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
    fn companies_search<'a>(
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

    /// `_compute_account_tax_fiscal_country(self)`, recording the call.
    fn fake_compute_fiscal_country<'a>(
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
            fixture.calls.push("_compute_account_tax_fiscal_country");
            fixture.fiscal_country_ids.push(ids);
            Ok(Ret::None)
        })
    }

    /// `_create_batch_payment_sequence(self)`, recording the call.
    fn fake_create_batch_payment_sequence<'a>(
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
            fixture.calls.push("_create_batch_payment_sequence");
            fixture.batch_payment_ids.push(ids);
            Ok(Ret::None)
        })
    }

    /// A registry with the fake `res.company`, on a null cursor: the hook
    /// flow runs without a database (`batches` = what each search returns).
    fn fixture(db: &'static str, batches: Vec<Vec<i64>>) -> Records {
        FIXTURES.lock().unwrap().push((
            db.to_string(),
            CompaniesFixture {
                batches,
                ..Default::default()
            },
        ));
        let mut registry = Registry::init(db, Vec::new());
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        // a `_search` override: the searches of the hook go through it
        company.methods.insert(
            "_search".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_search", companies_search)])),
        );
        company.methods.insert(
            "_compute_account_tax_fiscal_country".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_compute_account_tax_fiscal_country",
                fake_compute_fiscal_country,
            )])),
        );
        company.methods.insert(
            "_create_batch_payment_sequence".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_create_batch_payment_sequence",
                fake_create_batch_payment_sequence,
            )])),
        );
        registry.set_model("res.company", Arc::new(company));
        let env = Environment::null_cursor(Arc::new(registry));
        env.model("res.company")
    }

    #[test]
    fn test_manifest_names_post_init_only() {
        let hooks = hooks();
        assert!(hooks.post_init.is_some());
        assert!(hooks.pre_init.is_none());
        assert!(hooks.uninstall.is_none());
    }

    #[tokio::test]
    async fn test_post_init_computes_fiscal_country_then_creates_batch_sequences() {
        let carrier = fixture("account_hooks_db1", vec![vec![1, 2], vec![3]]);
        let hook = hooks().post_init.expect("the manifest names post_init_hook");
        hook(&carrier).await.unwrap();

        let fixture = fixture_of("account_hooks_db1");
        // the two searches: `_set_fiscal_country` first (all companies), then
        // `_create_batch_payment_sequence` (companies without a sequence)
        assert_eq!(fixture.searches.len(), 2);
        assert_eq!(fixture.searches[0].get("domain"), Some(&v!([])));
        assert_eq!(
            fixture.searches[1].get("domain"),
            Some(&v!([v!(["batch_payment_sequence_id", "=", false])]))
        );
        assert!(fixture.searches.iter().all(|search| {
            // no limit, and the default order of the class (Python passes no
            // `order=`; `search_fetch` falls back on `self._order` = `'id'`)
            search.get("limit").map_or(true, Value::is_null) && search.get("order").and_then(Value::as_str) == Some("id")
        }));
        // the methods ran on the search results, in the Python order
        assert_eq!(
            fixture.calls,
            vec!["_compute_account_tax_fiscal_country", "_create_batch_payment_sequence"]
        );
        assert_eq!(fixture.fiscal_country_ids, vec![vec![1, 2]]);
        assert_eq!(fixture.batch_payment_ids, vec![vec![3]]);
    }

    #[tokio::test]
    async fn test_post_init_without_companies() {
        let carrier = fixture("account_hooks_db2", vec![Vec::new(), Vec::new()]);
        let hook = hooks().post_init.expect("the manifest names post_init_hook");
        hook(&carrier).await.unwrap();

        let fixture = fixture_of("account_hooks_db2");
        // both helpers still run, on the empty recordsets the searches return
        assert_eq!(
            fixture.calls,
            vec!["_compute_account_tax_fiscal_country", "_create_batch_payment_sequence"]
        );
        assert_eq!(fixture.fiscal_country_ids, vec![Vec::<i64>::new()]);
        assert_eq!(fixture.batch_payment_ids, vec![Vec::<i64>::new()]);
    }
}
