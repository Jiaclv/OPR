//! Port of `odoo/addons/analytic/models/analytic_distribution_model.py`: the
//! `account.analytic.distribution.model` model
//! (analytic_distribution_model.py:9-99).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::CursorSqlExt;

use super::analytic_mixin::query_analytic_accounts_sql;
use super::shared::{ids_value, m2o_id_value};

/// `default=lambda self: self.env.company` (analytic_distribution_model.py:35).
fn default_company_id() -> odoo_orm::fields::MethodSpec {
    odoo_orm::fields::MethodSpec::Default(std::sync::Arc::new(|recs: &Records| {
        Box::pin(async move {
            let company = recs.env().company().await?;
            m2o_id_value(&company)
        })
    }))
}

/// `account.analytic.distribution.model` (`models.Model`): the models that
/// prefill the analytic distribution of other models.
pub struct AccountAnalyticDistributionModel;

impl ModelDef for AccountAnalyticDistributionModel {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            // `_inherit = ['analytic.mixin']`
            inherit: vec!["analytic.mixin".to_string()],
            ..ModelMeta::new("account.analytic.distribution.model") // _name
        }
        .description("Analytic Distribution Model") // _description
        .rec_name("create_date") // _rec_name
        .order("sequence, id desc") // _order
        .check_company_auto(true) // _check_company_auto
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::json("analytic_distribution").required(true),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::many2one("partner_id", "res.partner")
                .string("Partner")
                .ondelete("cascade")
                .help(
                    "Select a partner for which the analytic distribution will be used \
                     (e.g. create new customer invoice or Sales order if we select this partner, \
                     it will automatically take this as an analytic account)",
                ),
            FieldDef::many2one("partner_category_id", "res.partner.category")
                .string("Partner Category")
                .ondelete("cascade")
                .help(
                    "Select a partner category for which the analytic distribution will be used \
                     (e.g. create new customer invoice or Sales order if we select this partner, \
                     it will automatically take this as an analytic account)",
                ),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default(default_company_id())
                .ondelete("cascade")
                .help(
                    "Select a company for which the analytic distribution will be used \
                     (e.g. create new customer invoice or Sales order if we select this company, \
                     it will automatically take this as an analytic account)",
                ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // _check_company_domain = models.check_company_domain_parent_of
            Method::new("_check_company_domain", _check_company_domain),
            // @api.constrains('company_id')
            Method::new("_check_company_accounts", _check_company_accounts).constrains(&["company_id"]),
            // @api.model
            Method::new("_get_distribution", _get_distribution).model(),
            // @api.model
            Method::new("_get_default_search_domain_vals", _get_default_search_domain_vals).model(),
            // @api.model
            Method::new("_get_applicable_models", _get_applicable_models).model(),
            Method::new("_create_domain", _create_domain),
        ]
    }
}

method! {
    /// `_check_company_domain(companies)` (analytic_distribution_model.py:16):
    /// the class attribute `models.check_company_domain_parent_of`.
    async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(
            odoo_orm::models_company::check_company_domain_parent_of(recs, &companies).await?,
        ))
    }
}

method! {
    /// `_check_company_accounts(self)` (analytic_distribution_model.py:41):
    /// ensure accounts specific to a company aren't used in any distribution
    /// model that wouldn't be specific to the company.
    async fn _check_company_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // query = SQL("... ON ARRAY[account.id::text] && %s WHERE ...
        //              model.id = ANY(%s) ...",
        //             self._query_analytic_accounts('model'), self.ids)
        let accounts_sql = query_analytic_accounts_sql(recs, Some("model")).await?;
        let query = odoo_tools::sql::SQL::format(
            r#"
            SELECT model.id
              FROM account_analytic_distribution_model model
              JOIN account_analytic_account account
                ON ARRAY[account.id::text] && %s
             WHERE account.company_id IS NOT NULL AND model.id = ANY(%s)
               AND (model.company_id IS NULL OR model.company_id != account.company_id)
            "#,
            [
                odoo_tools::sql::SqlArg::Sql(accounts_sql),
                odoo_tools::sql::SqlArg::Value(ids_value(recs)),
            ],
        )?;
        recs.flush_model(Some(&["company_id", "analytic_distribution"])).await?;
        // self.env.cr.execute(query); if self.env.cr.dictfetchone(): raise
        let row = recs.env().cr().dictfetchone_sql(&query).await?;
        if row.is_some() {
            return Err(OdooError::user(
                "You defined a distribution with analytic account(s) belonging to a specific company but a model shared between companies or with a different company",
            ));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_distribution(vals)` (analytic_distribution_model.py:61): the
    /// combined distribution from all matching models, to prefill the
    /// analytic distribution field of other models.
    async fn _get_distribution(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // applicable_models = self._get_applicable_models(
        //     {k: v for k, v in vals.items() if k != 'related_root_plan_ids'})
        let mut filtered = Object::new();
        for (key, value) in &vals {
            if key != "related_root_plan_ids" {
                filtered.insert(key.clone(), value.clone());
            }
        }
        let applicable_models = super::shared::ret_records(
            recs
                .call("_get_applicable_models", &[Value::Object(filtered)], &Object::new())
                .await?,
            recs,
            "self._get_applicable_models",
        )?;

        // applied_plans = vals.get('related_root_plan_ids', self.env['account.analytic.plan'])
        let applied_ids: Vec<Id> = vals
            .get("related_root_plan_ids")
            .and_then(Value::to_ids)
            .unwrap_or_default()
            .into_iter()
            .map(Id::Db)
            .collect();
        let mut applied_plans = recs.model("account.analytic.plan").browse(applied_ids);
        let mut res = Object::new();
        for model in applicable_models.iter() {
            // ignore model if it contains an account having a root plan that
            // was already applied
            let current_plans = model.recs("distribution_analytic_account_ids").await?.recs("root_plan_id").await?;
            if !current_plans.is_empty() && applied_plans.intersect(&current_plans)?.is_empty() {
                applied_plans = applied_plans.concat_one(&current_plans)?;
                // res = self._merge_distribution(res, model.analytic_distribution |
                //     {'__update__': current_plans.mapped(lambda p: p._column_name())})
                let distribution = model.get("analytic_distribution").await?;
                let mut merged = distribution.as_object().cloned().unwrap_or_default();
                let mut column_names: Vec<Value> = Vec::new();
                for plan in current_plans.iter() {
                    let column = super::shared::ret_value(
                        plan.call("_column_name", &[], &Object::new()).await?,
                        "plan._column_name",
                    )?;
                    column_names.push(column);
                }
                merged.insert("__update__".to_string(), Value::from_vec(column_names));
                let ret = recs
                    .call("_merge_distribution", &[Value::Object(res.clone()), Value::Object(merged)], &Object::new())
                    .await?;
                res = match ret {
                    Ret::Value(value) => Object::from_value(&value)?,
                    _ => Object::new(),
                };
            }
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_get_default_search_domain_vals(self)` (analytic_distribution_model.py:79).
    async fn _get_default_search_domain_vals(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::Object(vals! {
            "company_id": false,
            "partner_id": false,
            "partner_category_id": v!([]),
        })))
    }
}

method! {
    /// `_get_applicable_models(vals)` (analytic_distribution_model.py:87).
    async fn _get_applicable_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // vals = self._get_default_search_domain_vals() | vals
        let ret = recs.call("_get_default_search_domain_vals", &[], &Object::new()).await?;
        let mut merged = match ret {
            Ret::Value(value) => Object::from_value(&value)?,
            _ => Object::new(),
        };
        for (key, value) in &vals {
            merged.insert(key.clone(), value.clone());
        }
        // domain = [self._create_domain(fname, value) for ...] (concatenated)
        let mut domain: Vec<Value> = Vec::new();
        for (fname, value) in &merged {
            let leaves = super::shared::ret_value(
                recs.call("_create_domain", &[Value::from(fname.as_str()), value.clone()], &Object::new()).await?,
                "self._create_domain",
            )?;
            domain.extend(leaves.as_slice().unwrap_or_default().iter().cloned());
        }
        let models = recs.search(&Value::from_vec(domain), 0, None, None).await?;
        Ok(Ret::Records(models))
    }
}

method! {
    /// `_create_domain(fname, value)` (analytic_distribution_model.py:94).
    async fn _create_domain(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if fname == "partner_category_id" {
            // [(fname, 'in', [*value, False])]
            let mut items = value.as_slice().unwrap_or_default().to_vec();
            items.push(v!(false));
            Ok(Ret::Value(v!([v!([fname.as_str(), "in", items])])))
        } else {
            Ok(Ret::Value(v!([v!([fname.as_str(), "in", v!([value, v!(false)])])])))
        }
    }
}

// ---------------------------------------------------------------------------
// Tests: the domain shapes and the distribution prefill.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::shared::fixture;

    fn value_of(ret: Ret) -> Value {
        match ret {
            Ret::Value(value) => value,
            _ => panic!("expected a value, got {ret:?}"),
        }
    }

    #[test]
    fn test_meta_and_fields_match_the_python_class() {
        let meta = AccountAnalyticDistributionModel.meta();
        assert_eq!(meta.name.as_deref(), Some("account.analytic.distribution.model"));
        assert_eq!(meta.description.as_deref(), Some("Analytic Distribution Model"));
        assert_eq!(meta.rec_name.as_deref(), Some("create_date"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id desc"));
        assert_eq!(meta.check_company_auto, Some(true));
        // `_inherit = ['analytic.mixin']`
        assert_eq!(meta.inherit, vec!["analytic.mixin".to_string()]);
        let fields = AccountAnalyticDistributionModel.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["analytic_distribution", "sequence", "partner_id", "partner_category_id", "company_id"]
        );
        // analytic_distribution required
        let field = fields.first().unwrap();
        assert_eq!(field.required, Some(true));
        // the cascade ondelete of the three many2one fields
        for field in fields.iter().skip(2) {
            assert!(
                matches!(&field.args, odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(policy), .. } if policy == "cascade"),
                "{} deletes in cascade",
                field.name
            );
        }
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let names: Vec<&str> = AccountAnalyticDistributionModel.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_check_company_domain",
                "_check_company_accounts",
                "_get_distribution",
                "_get_default_search_domain_vals",
                "_get_applicable_models",
                "_create_domain",
            ]
        );
        let methods = AccountAnalyticDistributionModel.methods();
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        assert!(flags_of("_get_distribution").model);
        assert!(flags_of("_get_default_search_domain_vals").model);
        assert!(flags_of("_get_applicable_models").model);
        assert_eq!(flags_of("_check_company_accounts").constrains, vec!["company_id"]);
    }

    #[tokio::test]
    async fn test_create_domain_shapes() {
        // analytic_distribution_model.py:94: the partner category searches in a
        // list, the others accept a single value or False.
        let models = fixture::recs("account.analytic.distribution.model");
        let ret = models
            .call("_create_domain", &[v!("partner_category_id"), v!([1, 2])], &Object::new())
            .await
            .unwrap();
        assert_eq!(value_of(ret), v!([v!(["partner_category_id", "in", v!([1, 2, v!(false)])])]));
        let ret = models
            .call("_create_domain", &[v!("partner_id"), v!(7)], &Object::new())
            .await
            .unwrap();
        assert_eq!(value_of(ret), v!([v!(["partner_id", "in", v!([7, v!(false)])])]));
    }

    #[tokio::test]
    async fn test_get_default_search_domain_vals() {
        let models = fixture::recs("account.analytic.distribution.model");
        let ret = models.call("_get_default_search_domain_vals", &[], &Object::new()).await.unwrap();
        assert_eq!(
            value_of(ret),
            Value::Object(vals! {"company_id": false, "partner_id": false, "partner_category_id": v!([])})
        );
    }

    #[tokio::test]
    async fn test_get_distribution_without_applicable_models() {
        // analytic_distribution_model.py:61: nothing applicable gives {}.
        let models = fixture::recs("account.analytic.distribution.model");
        let ret = models
            .call("_get_distribution", &[Value::Object(vals! {"partner_id": 1})], &Object::new())
            .await
            .unwrap();
        assert_eq!(value_of(ret), v!({}));
    }

    #[tokio::test]
    async fn test_check_company_domain_is_parent_of() {
        // analytic_distribution_model.py:16: the class attribute
        // `models.check_company_domain_parent_of` -- on the null fixture, the
        // parent-path lookup finds no company; the call must not crash on the
        // argument shapes.
        let models = fixture::recs("account.analytic.distribution.model");
        let ret = models.call("_check_company_domain", &[v!([])], &Object::new()).await;
        // an empty company list lets the shared records through
        let domain = value_of(ret.expect("the empty companies give a domain"));
        assert_eq!(domain, v!([v!(["company_id", "=", false])]));
    }
}
