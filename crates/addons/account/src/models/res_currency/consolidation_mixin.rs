//! Port of `odoo/addons/account/models/res_currency_rate_consolidation_mixin.py`
//! (unit account-mdl-res_currency): `ConsolidationRateMixin`
//! (`res.currency.rate.consolidation.mixin`) - the fields and methods that
//! give any model a `consolidation_rate` / `consolidation_currency_id` pair
//! converting its amounts to the currency of the current company.
//!
//! The `compute_sql` methods are the base implementations of the mixin; the
//! `account.move.line` override (`account_move_line.py:899`, with the CTA
//! periods) is ported by unit account-mdl-account_move_line and takes
//! precedence for that model, like in Python.

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, FloatDigits};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::query::{Query, TableOrName, TableSQL};
use odoo_tools::sql::{SqlArg, SQL};

use super::shared::{origin_id_of, rec_ids_value, ret_value};

/// The `TableSQL` argument of a `compute_sql` method (`(self, table)`), taken
/// back from its token.
fn table_of(args: &[Value], kwargs: &Object) -> OdooResult<TableSQL> {
    let mut p = Params::new(args, kwargs);
    let table_value: Value = p.get("table", Value::Null)?;
    p.done()?;
    TableSQL::from_token(&table_value)
}

/// The SQL of a `compute_sql` method packed as the `[sql, params]` pair the
/// field machinery expects.
fn sql_ret(sql: SQL) -> Ret {
    let (sql, params) = sql.sql_tuple();
    Ret::Value(v!([sql, v!(params)]))
}

/// `class ConsolidationRateMixin(models.AbstractModel)`
/// (res_currency_rate_consolidation_mixin.py:6): enable multi company
/// consolidation.
pub struct ConsolidationRateMixin;

impl ModelDef for ConsolidationRateMixin {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.currency.rate.consolidation.mixin") // _name
            .abstract_()                                        // models.AbstractModel
            .description("Enable multi company consolidation")   // _description
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::float("consolidation_rate")
                .string("Rate")
                .compute("_compute_consolidation_rate")
                .compute_sql("_compute_sql_consolidation_rate")
                .compute_sudo(true)
                .digits(FloatDigits::NoPrecision), // `digits=0`, `aggregator=None` (the default)
            FieldDef::many2one("consolidation_currency_id", "res.currency")
                .compute("_compute_consolidation_currency_id")
                .compute_sql("_compute_sql_consolidation_currency_id")
                .compute_sudo(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends_context('allowed_company_ids')
            Method::new("_compute_consolidation_rate", _compute_consolidation_rate)
                .depends_context(&["allowed_company_ids"]),
            Method::new("_compute_sql_consolidation_rate", _compute_sql_consolidation_rate),
            Method::new("_compute_sql_consolidation_currency_id", _compute_sql_consolidation_currency_id),
            // @api.depends_context('company')
            Method::new("_compute_consolidation_currency_id", _compute_consolidation_currency_id)
                .depends_context(&["company"]),
        ]
    }
}

method! {
    /// `_compute_consolidation_rate(self)` (res_currency_rate_consolidation_mixin.py:26),
    /// `@api.depends_context('allowed_company_ids')`: 1 when every company
    /// shares one currency, else the stored rate of each record.
    pub async fn _compute_consolidation_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies = recs.env().companies().await?;
        if companies.recs("currency_id").await?.len() <= 1 {
            recs.set("consolidation_rate", 1.0).await?;
            return Ok(Ret::None);
        }
        // `query = self._search([('id', 'in', self.ids)])`
        let ids = Value::from_vec(recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>());
        let domain = v!([v!(["id", "in", ids])]);
        let token = ret_value(recs.call("_search", &[], &vals! {"domain": domain}).await?, "_search")?;
        let query = Query::from_token(&token)
            .ok_or_else(|| OdooError::internal("._search did not return its query as a token"))?;
        // `line2rate = dict(self.env.execute_query(query.select(query.table.id,
        //  query.table.consolidation_rate)))`
        let table = query.table();
        let select = query.select(&[table.id()?, table.get_field_sql("consolidation_rate").await?])?;
        let rows = recs.env().execute_query(&select).await?;
        let mut line2rate = std::collections::HashMap::new();
        for row in &rows {
            if let (Some(key), Some(rate)) = (row.first().and_then(Value::to_i64), row.get(1)) {
                line2rate.insert(key, rate.clone());
            }
        }
        for record in recs.iter() {
            // `record.consolidation_rate = line2rate.get(record._origin.id, 1)`
            let rate = origin_id_of(&record)
                .and_then(|origin_id| line2rate.get(&origin_id).cloned())
                .unwrap_or(Value::Int(1));
            record.set("consolidation_rate", rate).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_consolidation_rate(self, table)`
    /// (res_currency_rate_consolidation_mixin.py:35): the SQL expression of
    /// `consolidation_rate` - a constant 1 when all the companies share one
    /// currency, else the closing rate of each line's company taken from the
    /// `current` map of `res.currency._get_parsed_rates`.
    pub async fn _compute_sql_consolidation_rate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let table = table_of(args, kwargs)?;
        let companies = recs.env().companies().await?;
        // Python: `if len(self.env.companies.currency_id) == 1: return SQL("1")`
        if companies.recs("currency_id").await?.len() == 1 {
            return Ok(sql_ret(SQL::new("1")?));
        }
        // `date_to = fields.Date.to_date(self.env.context.get('date_to'))`
        let date_to = recs.env().context().get("date_to").cloned().unwrap_or(Value::Bool(false));
        // `_rates, current = self.env['res.currency']._get_parsed_rates(
        //      self.env.companies - self.env.company, date_to, date_to)`
        let company = recs.env().company().await?;
        let other_companies = companies.difference(&company)?;
        let parsed = ret_value(
            recs.model("res.currency")
                .call(
                    "_get_parsed_rates",
                    &[rec_ids_value(&other_companies)?, date_to.clone(), date_to],
                    &Object::new(),
                )
                .await?,
            "res.currency._get_parsed_rates",
        )?;
        let parts = parsed.as_slice().unwrap_or(&[]);
        let current = match parts {
            [_rates, current] => current.clone(),
            _ => {
                return Err(OdooError::internal(
                    "res.currency._get_parsed_rates did not return [rates, current]",
                ))
            }
        };

        // `raw_rates_alias = table._make_alias('raw_currencies')`
        // `raw_rates_table = SQL("(SELECT %(current)s::jsonb AS current)", current=current)`
        let raw_rates_alias = table.make_alias("raw_currencies");
        let raw_rates_table = SQL::format("(SELECT %s::jsonb AS current)", [SqlArg::Value(current)])?;
        // `cta_alias = table._make_alias('current')`
        // `conversion_table = SQL("(SELECT (%(current)s->>(%(base_line_company)s::text))::numeric AS rate)", ...)`
        let cta_alias = table.make_alias("current");
        let base_line_company = table.get_field_sql("company_id").await?;
        let conversion_table = SQL::format(
            "(SELECT (%s->>(%s::text))::numeric AS rate)",
            [SqlArg::Sql(raw_rates_alias.get("current")?), SqlArg::Sql(base_line_company)],
        )?;
        table.query().add_join("JOIN", raw_rates_alias.alias().to_string(), Some(TableOrName::Sql(raw_rates_table)), SQL::new("TRUE")?)?;
        table
            .query()
            .add_join("LEFT JOIN LATERAL", cta_alias.alias().to_string(), Some(TableOrName::Sql(conversion_table)), SQL::new("TRUE")?)?;
        Ok(sql_ret(SQL::format("COALESCE(%s, 1)", [SqlArg::Sql(cta_alias.get("rate")?)])?))
    }
}

method! {
    /// `_compute_sql_consolidation_currency_id(self, table)`
    /// (res_currency_rate_consolidation_mixin.py:54): the currency of the
    /// current company, as a constant id parameter.
    pub async fn _compute_sql_consolidation_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = table_of(args, kwargs)?;
        // `return SQL("%s", self.env.company.currency_id.id)`
        let company = recs.env().company().await?;
        let currency_id = company.get("currency_id").await?;
        Ok(sql_ret(SQL::format("%s", [SqlArg::Value(currency_id)])?))
    }
}

method! {
    /// `_compute_consolidation_currency_id(self)`
    /// (res_currency_rate_consolidation_mixin.py:58),
    /// `@api.depends_context('company')`.
    pub async fn _compute_consolidation_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.consolidation_currency_id = self.env.company.currency_id`
        let company = recs.env().company().await?;
        let currency_id = company.get("currency_id").await?;
        recs.set("consolidation_currency_id", currency_id).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::fields::ComputeSqlSpec;
    use odoo_orm::identifiers::Id;
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    #[test]
    fn test_meta_describes_the_python_mixin() {
        let def = ConsolidationRateMixin;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("res.currency.rate.consolidation.mixin"));
        assert!(meta.abstract_);
        assert_eq!(meta.description.as_deref(), Some("Enable multi company consolidation"));
    }

    #[test]
    fn test_fields_declare_the_compute_sql_hooks() {
        let fields = ConsolidationRateMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["consolidation_rate", "consolidation_currency_id"]);
        let rate = fields.iter().find(|f| f.name == "consolidation_rate").unwrap();
        assert_eq!(rate.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_consolidation_rate"));
        assert!(matches!(
            rate.compute_sql,
            Some(ComputeSqlSpec::Name("_compute_sql_consolidation_rate")),
        ));
        assert_eq!(rate.compute_sudo, Some(true));
        let currency = fields.iter().find(|f| f.name == "consolidation_currency_id").unwrap();
        assert_eq!(currency.comodel(), Some("res.currency"));
        assert!(matches!(
            currency.compute_sql,
            Some(ComputeSqlSpec::Name("_compute_sql_consolidation_currency_id")),
        ));
    }

    #[test]
    fn test_methods_carry_the_depends_context() {
        let methods = ConsolidationRateMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_consolidation_rate",
                "_compute_sql_consolidation_rate",
                "_compute_sql_consolidation_currency_id",
                "_compute_consolidation_currency_id",
            ]
        );
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).unwrap().flags.clone();
        assert_eq!(flags_of("_compute_consolidation_rate").depends_context, vec!["allowed_company_ids"]);
        assert_eq!(flags_of("_compute_consolidation_currency_id").depends_context, vec!["company"]);
    }

    /// The mixin installed on a fixture `account.move.line`-like model; the
    /// computes run against a null cursor with one company in the context.
    fn test_env_with_mixin() -> odoo_orm::environments::Environment {
        let env = test_env_with_mixin_registry();
        env.derived(None, Some(vals! {"allowed_company_ids": v!([1])}), None).unwrap()
    }

    // The fake `res.users._get_company_ids`: the user belongs to company 1.
    method! {
        async fn fake_user_company_ids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!([1])))
        }
    }

    fn test_env_with_mixin_registry() -> odoo_orm::environments::Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("account.move.line", ModelMeta::new("account.move.line"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("company_id".into(), FieldDef::many2one("company_id", "res.company"));
        // the log-access columns `set` on real records stamps
        for (fname, field) in [
            ("write_uid", FieldDef::many2one("write_uid", "res.users")),
            ("write_date", FieldDef::datetime("write_date")),
            ("create_uid", FieldDef::many2one("create_uid", "res.users")),
            ("create_date", FieldDef::datetime("create_date")),
        ] {
            let mut field = field;
            field.setup_attrs("account.move.line", fname);
            class.fields.insert(fname.to_string(), field);
        }
        for method in odoo_orm::models::base_model_methods() {
            let name = method.name;
            let chains = class.methods.get(name).cloned();
            let mut methods_list = chains
                .map(|chain| chain.0.iter().map(|m| (**m).clone()).collect::<Vec<_>>())
                .unwrap_or_default();
            methods_list.push(method);
            class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(methods_list)));
        }
        for method in ConsolidationRateMixin.methods() {
            let name = method.name;
            let chains = class.methods.get(name).cloned();
            let mut methods_list = chains
                .map(|chain| chain.0.iter().map(|m| (**m).clone()).collect::<Vec<_>>())
                .unwrap_or_default();
            methods_list.insert(0, method);
            class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(methods_list)));
        }
        // the fields the computes read
        let mut rate = FieldDef::float("consolidation_rate").compute("_compute_consolidation_rate");
        rate.setup_attrs("account.move.line", "consolidation_rate");
        class.fields.insert("consolidation_rate".into(), rate);
        let mut currency = FieldDef::many2one("consolidation_currency_id", "res.currency");
        currency.setup_attrs("account.move.line", "consolidation_currency_id");
        class.fields.insert("consolidation_currency_id".into(), currency);
        registry.set_model("account.move.line", Arc::new(class));
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), FieldDef::id());
        company.fields.insert("currency_id".into(), FieldDef::many2one("currency_id", "res.currency"));
        registry.set_model("res.company", Arc::new(company));
        let mut currency = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        currency.fields.insert("id".into(), FieldDef::id());
        currency.fields.insert("name".into(), FieldDef::char("name"));
        registry.set_model("res.currency", Arc::new(currency));
        // `env.companies()` resolves the user's companies through res.users
        let mut user = ModelClass::new("res.users", ModelMeta::new("res.users"));
        user.fields.insert("id".into(), FieldDef::id());
        user.fields.insert("company_id".into(), FieldDef::many2one("company_id", "res.company"));
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        chains
            .entry("_get_company_ids".to_string())
            .or_default()
            .push(Method::new("_get_company_ids", fake_user_company_ids));
        user.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("res.users", Arc::new(user));
        // the record lookups of the fetch machinery consult ir.default
        let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        ir_default.fields.insert("id".into(), FieldDef::id());
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        ir_default.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("ir.default", Arc::new(ir_default));
        odoo_orm::environments::Environment::null_cursor(Arc::new(registry))
    }

    #[tokio::test]
    async fn test_consolidation_rate_is_one_with_a_single_company_currency() {
        let env = test_env_with_mixin();
        let class = env.registry().models.get("account.move.line").unwrap().clone();
        let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
        // cache the company's currency (a null-cursor fetch of company 1
        // would walk the whole defaults machinery)
        let company = env.model("res.company").browse(vec![Id::Db(1)]);
        company.update_cache(vals! {"currency_id": v!(7)}, false).await.unwrap();
        // one company in `allowed_company_ids`: a single currency, rate 1
        recs.call("_compute_consolidation_rate", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("consolidation_rate").await.unwrap(), v!(1.0));
    }

    #[tokio::test]
    async fn test_consolidation_currency_id_copies_the_company_currency() {
        let env = test_env_with_mixin();
        let class = env.registry().models.get("account.move.line").unwrap().clone();
        // `env.company` is company 1 of the context; give it currency 7 (a
        // real Db id with the value in the cache — `new_record` would give a
        // fresh NewId the fetch cannot see)
        let company = env.model("res.company").browse(vec![Id::Db(1)]);
        company.update_cache(vals! {"currency_id": v!(7)}, false).await.unwrap();
        let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
        recs.call("_compute_consolidation_currency_id", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("consolidation_currency_id").await.unwrap(), v!(7));
    }
}
