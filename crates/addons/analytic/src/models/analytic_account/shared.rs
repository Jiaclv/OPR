//! Small helpers shared by the submodules of the analytic unit: the
//! `Value`-boundary plumbing for recordsets (ids travel instead of records,
//! contract §14) and the `Ret` unwrapping of dynamic calls.

use odoo::prelude::*;
use odoo_orm::prelude::*;

/// The ids of a recordset as a `Value` list (Python keeps the recordset).
pub(crate) fn ids_value(recs: &Records) -> Value {
    Value::from_vec(recs.ids().iter().map(Id::to_value))
}

/// The id of a singleton many2one-target recordset as a value (`False` when
/// empty, like Python's `record.id` being `False` on an empty recordset).
pub(crate) fn m2o_id_value(recs: &Records) -> OdooResult<Value> {
    Ok(match recs.ids() {
        [] => v!(false),
        [id] => id.to_value(),
        _ => return Err(OdooError::internal("expected a singleton recordset, got several records")),
    })
}

/// Unwrap the `Ret` of a dynamic call that must return a value.
pub(crate) fn ret_value(ret: Ret, _what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Null),
        // contract §14: a recordset result crosses as its ids
        Ret::Records(recs) => Ok(ids_value(&recs)),
    }
}

/// Unwrap the `Ret` of a dynamic call that must return a `Value`, erroring on
/// `Ret::None` (Python would have raised on `None` there).
pub(crate) fn ret_required(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Err(OdooError::internal(format!("{what} did not return a value"))),
        Ret::Records(recs) => Ok(ids_value(&recs)),
    }
}

/// Unwrap the `Ret` of a dynamic call on ``model`` that must return a
/// recordset: a `Ret::Records` passes, a value is browsed as ids on ``model``
/// (contract §14), `Ret::None` gives the empty recordset.
pub(crate) fn ret_records(ret: Ret, model: &Records, _what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(value) => {
            let ids: Vec<Id> = value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|id| id.to_i64().map(Id::Db))
                .collect();
            Ok(model.browse(ids))
        }
    }
}

/// The test fixture of the unit: a registry composing the model definitions of
/// the unit (in composition order, the `_inherit` parents first) plus the
/// minimal stand-ins of the foreign parents, over a null cursor.
#[cfg(test)]
pub(crate) mod fixture {
    use std::sync::Arc;

    use odoo::init::SUPERUSER_ID;
    use odoo::prelude::*;
    use odoo::sql_db::Cursor;
    use odoo_orm::addon::ModelDef;
    use odoo_orm::environments::Environment;
    use odoo_orm::prelude::*;
    use odoo_orm::registry::Registry;

    /// A minimal `base`: every model implicitly inherits from it.
    pub struct BaseStub;
    impl ModelDef for BaseStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("base").abstract_().description("Base")
        }
    }

    /// A minimal `mail.thread`: the analytic account inherits it and the
    /// composition needs the parent defined.
    pub struct MailThreadStub;
    impl ModelDef for MailThreadStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("mail.thread").abstract_().description("Mail Thread")
        }
    }

    /// A minimal `ir.config_parameter`: `get_int` answers null (the test
    /// database has no system parameter).
    pub struct IrConfigParameterStub;
    impl ModelDef for IrConfigParameterStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("ir.config_parameter").description("System Parameter")
        }
        fn methods(&self) -> Vec<Method> {
            vec![Method::new(
                "get_int",
                |_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| {
                    Box::pin(async { Ok(Ret::Value(Value::Null)) })
                },
            )]
        }
    }

    /// Minimal `res.users` / `res.company` / `res.currency` / `res.partner`:
    /// the comodels the field navigation of the unit touches (`env.user()`,
    /// the company/currency/partner columns).
    pub struct ResUsersStub;
    impl ModelDef for ResUsersStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("res.users").description("Users")
        }
    }

    pub struct ResCompanyStub;
    impl ModelDef for ResCompanyStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("res.company").description("Companies")
        }
    }

    pub struct ResCurrencyStub;
    impl ModelDef for ResCurrencyStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("res.currency").description("Currencies")
        }
    }

    pub struct ResPartnerStub;
    impl ModelDef for ResPartnerStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("res.partner").description("Partner")
        }
    }

    /// Minimal `res.groups` / `res.config.settings`: the pure extensions of
    /// the unit extend them.
    pub struct ResGroupsStub;
    impl ModelDef for ResGroupsStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("res.groups").description("Access Groups")
        }
        fn methods(&self) -> Vec<Method> {
            vec![Method::new(
                "_get_light_group_xmlids",
                |_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| {
                    Box::pin(async { Ok(Ret::Value(v!([]))) })
                },
            )]
        }
    }

    pub struct ResConfigSettingsStub;
    impl ModelDef for ResConfigSettingsStub {
        fn module(&self) -> &'static str {
            "analytic_test"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("res.config.settings").transient().description("Settings")
        }
    }

    /// The definitions of the unit in composition order (the task's `defs()`
    /// keeps the Python file order; the tests load the parents first).
    pub fn defs_in_load_order() -> Vec<Arc<dyn ModelDef>> {
        vec![
            Arc::new(BaseStub),
            Arc::new(MailThreadStub),
            Arc::new(ResUsersStub),
            Arc::new(ResCompanyStub),
            Arc::new(ResCurrencyStub),
            Arc::new(ResPartnerStub),
            Arc::new(IrConfigParameterStub),
            Arc::new(ResGroupsStub),
            Arc::new(ResConfigSettingsStub),
            Arc::new(super::super::analytic_plan::AccountAnalyticPlan),
            Arc::new(super::super::analytic_plan::AccountAnalyticApplicability),
            Arc::new(super::super::analytic_mixin::AnalyticMixin),
            Arc::new(super::super::analytic_line::AnalyticPlanFieldsMixin),
            Arc::new(super::super::analytic_line::AccountAnalyticLine),
            Arc::new(super::super::analytic_account_model::AccountAnalyticAccount),
            Arc::new(super::super::analytic_distribution_model::AccountAnalyticDistributionModel),
            Arc::new(super::super::ir_config_parameter::IrConfigParameter),
            Arc::new(super::super::res_config_settings::ResConfigSettings),
            Arc::new(super::super::res_groups::ResGroups),
        ]
    }

    /// The environment of the fixture: superuser (no access rules) over a
    /// null cursor (every statement succeeds, queries return no rows). The
    /// context carries `tz` (so the date helpers don't need `res.users`) and
    /// the transaction gets the `default` ormcache layer of the registry.
    pub fn env() -> Environment {
        let mut registry = Registry::init("analytic_test_db", Vec::new());
        registry
            .load_module("analytic_test", &defs_in_load_order())
            .expect("the unit definitions compose");
        let env = Environment::new(
            Cursor::null("analytic_test_db"),
            SUPERUSER_ID,
            vals! {"tz": "UTC"},
            true,
            Arc::new(registry),
        )
        .expect("test environment");
        // the registry cache layers are only copied on a real setup; create
        // the `default` layer the ormcache methods need
        env.transaction().invalidate_ormcache("default");
        env
    }

    /// An empty recordset of ``model_name`` in the fixture environment.
    pub fn recs(model_name: &str) -> Records {
        env().model(model_name)
    }
}
