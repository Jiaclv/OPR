//! Test fixtures shared by the submodules: a null-cursor environment whose
//! registry holds the report models of this unit (their fields, the unit's
//! methods over the base chains) and the stub models the methods touch
//! (`res.company`, `res.currency`, `account.account`), like the registry
//! composition would build them. The `_check_hash_integrity` /
//! `res.currency.is_zero` stubs stand for the methods of the other units.

use std::collections::HashMap;
use std::sync::Arc as StdArc;

use odoo::prelude::*;

use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

/// A `block_on` for the async tests: the futures never await real I/O, so a
/// poll loop with a no-op waker is enough.
pub fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: StdArc<Self>) {}
    }
    let waker = Waker::from(StdArc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// A field of ``model`` with the attributes the registry composition computes
/// ([`FieldDef::setup_attrs`]).
fn defined(model: &str, field: FieldDef) -> FieldDef {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(model, &name);
    field
}

/// A `ModelClass` with only the `id` field (a stub comodel).
fn stub_class(name: &str) -> ModelClass {
    let mut class = ModelClass::new(name, ModelMeta::new(name));
    class.fields.insert("id".into(), defined(name, FieldDef::id()));
    class
}

// The stub `res.currency.is_zero(amount)`: zero amounts only (the real
// method rounds on the currency, unit base-res-currency).
odoo_orm::method! {
    async fn stub_is_zero(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: f64 = p.get("amount", 0.0)?;
        p.done()?;
        Ok(Ret::Value(Value::Bool(amount == 0.0)))
    }
}

// The stub `res.company._check_hash_integrity()`: one truthy result key
// (the real method is the unit of `models/company_2.rs`).
odoo_orm::method! {
    async fn stub_check_hash_integrity(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!({"hash_integrity": true})))
    }
}

/// The registry of the fixture. The report models carry the fields the tests
/// read; the methods are this unit's over the base chains.
pub fn fixture_registry() -> Registry {
    let mut registry = Registry::init("account_report_hash_integrity", Vec::new());

    // -- the report models of this unit --------------------------------------
    let mut valuation = ModelClass::new(
        "account.stock.valuation.report",
        ModelMeta::new("account.stock.valuation.report").description("Stock Valuation").abstract_(),
    );
    valuation.fields.insert("id".into(), defined("account.stock.valuation.report", FieldDef::id()));
    install_methods(&mut valuation, super::stock_valuation_report::StockValuationReport.methods());
    registry.set_model("account.stock.valuation.report", StdArc::new(valuation));

    let mut hash_integrity = ModelClass::new(
        "report.account.report_hash_integrity",
        ModelMeta::new("report.account.report_hash_integrity")
            .description("Get hash integrity result as PDF.")
            .abstract_(),
    );
    hash_integrity.fields.insert(
        "id".into(),
        defined("report.account.report_hash_integrity", FieldDef::id()),
    );
    install_methods(
        &mut hash_integrity,
        super::hash_integrity::ReportAccountReportHashIntegrity.methods(),
    );
    registry.set_model("report.account.report_hash_integrity", StdArc::new(hash_integrity));

    // -- res.company: the currency the accrual amounts round on --------------
    let mut company = stub_class("res.company");
    company.fields.insert(
        "currency_id".into(),
        defined("res.company", FieldDef::many2one("currency_id", "res.currency")),
    );
    company
        .fields
        .insert("name".into(), defined("res.company", FieldDef::char("name")));
    company.methods.insert(
        "_check_hash_integrity".to_string(),
        StdArc::new(MethodChain::from_methods(vec![Method::new(
            "_check_hash_integrity",
            stub_check_hash_integrity,
        )])),
    );
    registry.set_model("res.company", StdArc::new(company));

    // -- res.currency: the is_zero stub ---------------------------------------
    let mut currency = stub_class("res.currency");
    currency.fields.insert("name".into(), defined("res.currency", FieldDef::char("name")));
    currency.methods.insert(
        "is_zero".to_string(),
        StdArc::new(MethodChain::from_methods(vec![Method::new("is_zero", stub_is_zero)])),
    );
    registry.set_model("res.currency", StdArc::new(currency));

    // -- account.account: the display names of the accrual lines --------------
    let mut account = stub_class("account.account");
    account.fields.insert("name".into(), defined("account.account", FieldDef::char("name")));
    account.fields.insert("code".into(), defined("account.account", FieldDef::char("code")));
    account
        .fields
        .insert("display_name".into(), defined("account.account", FieldDef::char("display_name")));
    registry.set_model("account.account", StdArc::new(account));

    // -- res.users: the user the environments resolve -------------------------
    registry.set_model("res.users", StdArc::new(stub_class("res.users")));

    registry
}

/// This unit's methods (most-derived) over the base chains, like the registry
/// composition does.
fn install_methods(class: &mut ModelClass, unit_methods: Vec<Method>) {
    let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
    for method in unit_methods {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for method in odoo_orm::models::base_model_methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for (name, methods) in chains {
        class.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
    }
}

thread_local! {
    /// The fixture environment of the test thread: one registry + one
    /// null-cursor environment, shared by every `recs`/`cached` call (like
    /// one Python test env).
    static FIXTURE_ENV: odoo_orm::environments::Environment = {
        let registry = StdArc::new(fixture_registry());
        odoo_orm::environments::Environment::null_cursor(registry)
    };
}

/// A recordset of ``model`` in the fixture environment, with
/// `allowed_company_ids = [1]` in the context so that `env.company` resolves
/// to `res.company` browse(1) without a database.
pub fn recs_of(model: &str) -> Records {
    FIXTURE_ENV.with(|env| {
        env.model(model).with_context(vals! {"allowed_company_ids": v!([1])})
    })
}

/// A recordset of `account.stock.valuation.report`.
pub fn report_recs() -> Records {
    recs_of("account.stock.valuation.report")
}

/// A recordset of `report.account.report_hash_integrity`.
pub fn hash_recs() -> Records {
    recs_of("report.account.report_hash_integrity")
}

/// A record of ``model`` (database id ``db_id``) with ``values`` in the cache.
pub fn cached(model: &str, db_id: i64, values: Object) -> Records {
    let record = recs_of(model).browse(Id::Db(db_id));
    block_on(async { record.update_cache(values, false).await }).expect("update_cache");
    record
}
