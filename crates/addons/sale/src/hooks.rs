//! Port of `odoo/addons/sale/__init__.py` (unit sale-hooks): the lifecycle
//! hook its manifest names — `post_init_hook: '_post_init_hook'` — with its
//! helpers `_synchronize_crons`, `_setup_downpayment_account` and
//! `_setup_accrual_accounts` (the `from . import const, controllers, models,
//! report, wizard` of the Python file are the `lib.rs` submodules of this
//! crate, plus [`PARAM_CRON_MAPPING`] below).

use odoo::prelude::*;

use odoo_orm::addon::AddonHooks;
use odoo_orm::environments::Environment;
use odoo_orm::method::{BoxedMethod, Ret};
use odoo_orm::records::Records;

/// `PARAM_CRON_MAPPING` (sale/const.py): mapping of config parameters to the
/// crons they toggle. A local copy of the constant — `sale/const.rs` is the
/// separate unit sale-tls-const; the integrator points this at
/// `crate::const::PARAM_CRON_MAPPING`.
const PARAM_CRON_MAPPING: &[(&str, &str)] = &[("sale.async_emails", "sale.send_pending_emails_cron")];

/// The lifecycle hooks the manifest of the addon names (`None` where it names
/// none): sale names `post_init_hook: '_post_init_hook'` and no pre-init or
/// uninstall hook.
pub fn hooks() -> AddonHooks {
    AddonHooks {
        pre_init: None,
        post_init: Some(_post_init_hook),
        uninstall: None,
    }
}

/// `_post_init_hook(env)` (sale/__init__.py:9), the `post_init_hook`.
///
/// Python receives the `Environment`; the port passes an empty recordset
/// carrying the environment of the loading (`recs.env`).
pub fn _post_init_hook<'a>(recs: &'a Records) -> BoxedMethod<'a> {
    Box::pin(async move {
        let env = recs.env();
        _synchronize_crons(env).await?;
        _setup_downpayment_account(env).await?;
        _setup_accrual_accounts(env).await?;
        Ok(Ret::None)
    })
}

/// `_synchronize_crons(env)` (sale/__init__.py:15): toggle every cron of
/// `const.PARAM_CRON_MAPPING` with its config parameter.
async fn _synchronize_crons(env: &Environment) -> OdooResult<()> {
    for (param, cron_xmlid) in PARAM_CRON_MAPPING {
        if let Some(cron) = env.ref_(cron_xmlid, false).await? {
            // Python: `cron.active = env["ir.config_parameter"].get_bool(param)`
            let Ret::Value(active) = env
                .model("ir.config_parameter")
                .call("get_bool", &[Value::from(*param)], &Object::new())
                .await?
            else {
                return Err(OdooError::internal(
                    "ir.config_parameter.get_bool did not return a value",
                ));
            };
            cron.set("active", active).await?;
        }
    }
    Ok(())
}

/// `_setup_downpayment_account(env)` (sale/__init__.py:21): reload the
/// `downpayment_account_id` template data on every company.
///
/// The Python argument is a set literal (`{"downpayment_account_id"}`); sets
/// have no `Value`, so the field names travel as a list (the convention of
/// `account.chart.template._load_pre_defined_data`).
async fn _setup_downpayment_account(env: &Environment) -> OdooResult<()> {
    env.model("account.chart.template")
        .call(
            "_load_pre_defined_data",
            &[v!({"res.company": v!(["downpayment_account_id"])})],
            &Object::new(),
        )
        .await?;
    Ok(())
}

/// `_setup_accrual_accounts(env)` (sale/__init__.py:27): reload the accrual
/// account template data on every company. The Python argument is a set
/// literal; sets have no `Value`, so the field names travel as a list.
async fn _setup_accrual_accounts(env: &Environment) -> OdooResult<()> {
    env.model("account.chart.template")
        .call(
            "_load_pre_defined_data",
            &[v!({"res.company": v!(["account_invoices_to_issue_id", "account_invoiced_not_delivered_id"])})],
            &Object::new(),
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::method::{Method, MethodCtx, Params};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::*;

    /// What the fakes observed, per test database (each test registers its
    /// entry under its own db name, so the tests can run in parallel).
    static FIXTURES: Mutex<Vec<(String, SaleFixture)>> = Mutex::new(Vec::new());

    #[derive(Clone, Default)]
    struct SaleFixture {
        /// What `ir.model.data._xmlid_to_res_model_res_id` answers:
        /// `None` = no record for the xmlid.
        xmlid: Option<(&'static str, i64)>,
        /// The value `ir.config_parameter.get_bool` answers.
        get_bool_value: bool,
        /// The keys of every `get_bool` call, in order.
        get_bool_keys: Vec<String>,
        /// The `spec` of every `_load_pre_defined_data` call, in order.
        load_specs: Vec<Value>,
        /// The model methods the hook called, in order.
        calls: Vec<&'static str>,
    }

    fn fixture_of(db: &str) -> SaleFixture {
        FIXTURES
            .lock()
            .unwrap()
            .iter()
            .find(|(name, _)| name == db)
            .map(|(_, fixture)| fixture.clone())
            .expect("the test registered its fixture")
    }

    /// `_xmlid_to_res_model_res_id(self, xml_id, raise_if_not_found=False)`:
    /// the fixture answers what the test queued.
    fn fake_xmlid_to_res_model_res_id<'a>(
        _recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let _xml_id: String = p.get("xml_id", String::new())?;
            let _raise_if_not_found: bool = p.get("raise_if_not_found", false)?;
            p.done()?;
            let db = _recs.env().cr().dbname().to_string();
            let answer = FIXTURES
                .lock()
                .unwrap()
                .iter()
                .find(|(name, _)| *name == db)
                .and_then(|(_, fixture)| fixture.xmlid);
            Ok(Ret::Value(match answer {
                Some((res_model, res_id)) => v!([res_model, res_id]),
                // Python returns `(False, False)` for an unknown xmlid
                None => v!([false, false]),
            }))
        })
    }

    /// `exists(self)`: the fixture always answers "the record exists".
    fn fake_cron_exists<'a>(
        recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move { Ok(Ret::Records(recs.clone())) })
    }

    /// `check_access(self, operation)`: the fixture always allows (writing
    /// `cron.active` goes through it).
    fn fake_cron_check_access<'a>(
        _recs: &'a Records,
        _args: &'a [Value],
        _kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move { Ok(Ret::None) })
    }

    /// `get_bool(self, key, default=False)`, recording its key.
    fn fake_get_bool<'a>(
        recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let key: String = p.get("key", String::new())?;
            let _default: bool = p.get("default", false)?;
            p.done()?;
            let db = recs.env().cr().dbname().to_string();
            let mut fixtures = FIXTURES.lock().unwrap();
            let fixture = fixtures
                .iter_mut()
                .find(|(name, _)| *name == db)
                .map(|(_, fixture)| fixture)
                .expect("the test registered its fixture");
            fixture.calls.push("get_bool");
            fixture.get_bool_keys.push(key);
            Ok(Ret::Value(Value::Bool(fixture.get_bool_value)))
        })
    }

    /// `_load_pre_defined_data(self, spec)`, recording its spec.
    fn fake_load_pre_defined_data<'a>(
        recs: &'a Records,
        args: &'a [Value],
        kwargs: &'a Object,
        _cx: &'a mut MethodCtx,
    ) -> BoxedMethod<'a> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let spec: Value = p.get("spec", Value::Null)?;
            p.done()?;
            let db = recs.env().cr().dbname().to_string();
            let mut fixtures = FIXTURES.lock().unwrap();
            let fixture = fixtures
                .iter_mut()
                .find(|(name, _)| *name == db)
                .map(|(_, fixture)| fixture)
                .expect("the test registered its fixture");
            fixture.calls.push("_load_pre_defined_data");
            fixture.load_specs.push(spec);
            Ok(Ret::None)
        })
    }

    /// The BaseModel methods of the port (contract §6): a fixture class uses
    /// them so its field access goes through the real machinery
    /// (`check_access`, `check_field_access`, ...), like the test fixtures of
    /// `odoo-orm` do.
    fn install_base_methods(class: &mut ModelClass) {
        for method in odoo_orm::models::base_model_methods() {
            class
                .methods
                .insert(method.name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
        }
    }

    /// A registry with the fakes of the four models the hook touches, on a
    /// null cursor: the hook flow runs without a database.
    fn fixture(db: &'static str, xmlid: Option<(&'static str, i64)>, get_bool_value: bool) -> Records {
        FIXTURES.lock().unwrap().push((
            db.to_string(),
            SaleFixture {
                xmlid,
                get_bool_value,
                ..Default::default()
            },
        ));
        let mut registry = Registry::init(db, Vec::new());
        // `ir.cron` with its `active` flag, whose `exists()` always succeeds.
        // A fixture class without the log-access columns (`write` skips them),
        // declaring its fields like the registry composition does
        // (`setup_attrs`, contract §8)
        let mut cron = ModelClass::new("ir.cron", ModelMeta::new("ir.cron").log_access(false));
        for (name, field) in [("id", FieldDef::id()), ("active", FieldDef::boolean("active").store(true))] {
            let mut field = field;
            field.setup_attrs("ir.cron", name);
            cron.fields.insert(name.to_string(), field);
        }
        install_base_methods(&mut cron);
        cron.methods.insert(
            "exists".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("exists", fake_cron_exists)])),
        );
        cron.methods.insert(
            "check_access".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("check_access", fake_cron_check_access)])),
        );
        registry.set_model("ir.cron", Arc::new(cron));
        // `ir.model.data` answering the queued xmlid
        let mut ir_model_data = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
        ir_model_data.methods.insert(
            "_xmlid_to_res_model_res_id".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_xmlid_to_res_model_res_id",
                fake_xmlid_to_res_model_res_id,
            )])),
        );
        registry.set_model("ir.model.data", Arc::new(ir_model_data));
        // `ir.config_parameter`
        let mut config_parameter = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        config_parameter.methods.insert(
            "get_bool".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("get_bool", fake_get_bool)])),
        );
        registry.set_model("ir.config_parameter", Arc::new(config_parameter));
        // `account.chart.template`
        let mut chart_template = ModelClass::new("account.chart.template", ModelMeta::new("account.chart.template"));
        chart_template.methods.insert(
            "_load_pre_defined_data".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "_load_pre_defined_data",
                fake_load_pre_defined_data,
            )])),
        );
        registry.set_model("account.chart.template", Arc::new(chart_template));
        let env = Environment::null_cursor(Arc::new(registry));
        env.model("ir.cron")
    }

    #[test]
    fn test_manifest_names_post_init_only() {
        let hooks = hooks();
        assert!(hooks.post_init.is_some());
        assert!(hooks.pre_init.is_none());
        assert!(hooks.uninstall.is_none());
    }

    #[tokio::test]
    async fn test_post_init_hook_synchronizes_the_cron_then_loads_the_data() {
        let carrier = fixture("sale_hooks_db1", Some(("ir.cron", 42)), true);
        let hook = hooks().post_init.expect("the manifest names post_init_hook");
        hook(&carrier).await.unwrap();

        let fixture = fixture_of("sale_hooks_db1");
        // the three setups ran, in the Python order: the crons first, then the
        // two `_load_pre_defined_data` calls
        assert_eq!(
            fixture.calls,
            vec!["get_bool", "_load_pre_defined_data", "_load_pre_defined_data"]
        );
        // `_synchronize_crons` read the parameter of `PARAM_CRON_MAPPING` and
        // wrote it to `cron.active` (`sale.async_emails` → get_bool → True)
        assert_eq!(fixture.get_bool_keys, vec!["sale.async_emails".to_string()]);
        let cron = carrier.env().model("ir.cron").browse(42);
        assert_eq!(cron.get("active").await.unwrap().is_truthy(), true);
        // `_setup_downpayment_account` and `_setup_accrual_accounts`: the
        // specs, with the Python set literals as lists
        assert_eq!(
            fixture.load_specs,
            vec![
                v!({"res.company": v!(["downpayment_account_id"])}),
                v!({"res.company": v!(["account_invoices_to_issue_id", "account_invoiced_not_delivered_id"])}),
            ]
        );
    }

    #[tokio::test]
    async fn test_synchronize_crons_skips_a_missing_cron() {
        // the xmlid resolves to no record: `env.ref(..., raise_if_not_found=False)`
        // answers None and the parameter is never read
        let carrier = fixture("sale_hooks_db2", None, true);
        let hook = hooks().post_init.expect("the manifest names post_init_hook");
        hook(&carrier).await.unwrap();

        let fixture = fixture_of("sale_hooks_db2");
        assert_eq!(
            fixture.calls,
            vec!["_load_pre_defined_data", "_load_pre_defined_data"],
            "get_bool is not called without its cron"
        );
    }
}
