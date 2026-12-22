//! Port of `odoo/addons/account/models/digest.py` (unit
//! account-mdl-decimal_precision): the `DigestDigest` extension adding the
//! "Revenue" KPI to the digest emails.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class DigestDigest(models.Model)` (digest.py:7): `_inherit = 'digest.digest'`.
pub struct DigestDigest;

impl ModelDef for DigestDigest {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["digest.digest"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // kpi_account_total_revenue = fields.Boolean('Revenue')
            FieldDef::boolean("kpi_account_total_revenue").string("Revenue"),
            // kpi_account_total_revenue_value = fields.Monetary(compute=...) —
            // Monetary without currency_field uses the model's default
            // `currency_id`
            FieldDef::monetary("kpi_account_total_revenue_value", "currency_id")
                .compute("_compute_kpi_account_total_revenue_value"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_kpi_account_total_revenue_value", compute_kpi_account_total_revenue_value),
            Method::new("_get_kpi_custom_settings", get_kpi_custom_settings),
        ]
    }
}

/// The `Value` of a call that must carry one (`Ret::None` reads as the falsy
/// `False`, like a falsy Python value).
fn call_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The database id of a single-record recordset (an unsaved record is an
/// internal error, like `int(NewId)` through the SQL layer).
fn int_id_of(recs: &Records, what: &str) -> OdooResult<i64> {
    recs.ids()
        .first()
        .and_then(|id| id.as_i64())
        .ok_or_else(|| OdooError::internal(format!("{what} has no database id")))
}

odoo_orm::method! {
    /// `_compute_kpi_account_total_revenue_value(self)` (digest.py:13): the
    /// turnover of the companies of the digests over the KPI period, negated
    /// (the income balances are stored positive).
    pub async fn compute_kpi_account_total_revenue_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self._raise_if_not_member_of('account.group_account_invoice')`
        recs.call("_raise_if_not_member_of", &[v!("account.group_account_invoice")], &Object::new()).await?;
        // `start, end, companies = self._get_kpi_compute_parameters()` — the
        // recordset travels as ids through the dynamic call (contract §14)
        let parameters = call_value(
            recs.call("_get_kpi_compute_parameters", &[], &Object::new()).await?,
            "_get_kpi_compute_parameters",
        )?;
        let parameters = parameters
            .as_slice()
            .filter(|parts| parts.len() >= 3)
            .ok_or_else(|| OdooError::internal("_get_kpi_compute_parameters did not return a triple"))?
            .to_vec();
        let start = parameters[0].clone();
        let end = parameters[1].clone();
        let company_ids = ids_of_value(&parameters[2]);

        // `total_per_companies = dict(self.env['account.move.line'].sudo()._read_group(
        //     groupby=['company_id'], aggregates=['balance:sum'], domain=[...]))`
        let kwargs = vals! {
            "groupby": v!(["company_id"]),
            "aggregates": v!(["balance:sum"]),
            "domain": v!([
                v!(["company_id", "in", Value::from_vec(company_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())]),
                v!(["date", ">", start]),
                v!(["date", "<=", end]),
                v!(["account_id.internal_group", "=", "income"]),
                v!(["parent_state", "=", "posted"]),
            ]),
        };
        let rows = call_value(
            recs.model("account.move.line").sudo(true).call("_read_group", &[], &kwargs).await?,
            "account.move.line._read_group",
        )?;
        let mut total_per_companies: Vec<(Value, f64)> = Vec::new();
        for row in rows.as_slice().unwrap_or_default() {
            let row = row
                .as_slice()
                .filter(|cells| cells.len() >= 2)
                .ok_or_else(|| OdooError::internal("_read_group did not return (company_id, balance) tuples"))?;
            total_per_companies.push((row[0].clone(), row[1].to_f64().unwrap_or(0.0)));
        }

        for record in recs.iter() {
            // `company = record.company_id or self.env.company`
            let company_id = record.get("company_id").await?;
            let company_id = if company_id.is_truthy() {
                company_id
            } else {
                Value::Int(int_id_of(&recs.env().company().await?, "the env company")?)
            };
            let total = total_per_companies
                .iter()
                .find(|(key, _)| key == &company_id)
                .map(|(_, total)| *total)
                .unwrap_or(0.0);
            // `record.kpi_account_total_revenue_value = -total_per_companies.get(company, 0)`
            record.set("kpi_account_total_revenue_value", Value::from(-total)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_kpi_custom_settings(self, company, user)` (digest.py:33): where
    /// the Revenue KPI of the digest mail links to and in which order it
    /// shows.
    pub async fn get_kpi_custom_settings(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _company: Value = p.get("company", Value::Null)?;
        let _user: Value = p.get("user", Value::Null)?;
        p.done()?;
        // `res = super()._get_kpi_custom_settings(company, user)`
        let mut res = cx
            .call_super(recs, args, kwargs)
            .await
            .and_then(|ret| ret_value_object(ret, "_get_kpi_custom_settings"))?;
        // `menu_id = self.env.ref('account.menu_finance').id`
        let menu = recs
            .env()
            .ref_("account.menu_finance", true)
            .await?
            .ok_or_else(|| OdooError::internal("env.ref(account.menu_finance) not found"))?;
        let menu_id = int_id_of(&menu, "account.menu_finance")?;
        // `res['kpi_action']['kpi_account_total_revenue'] = f'account.action_move_out_invoice_type?menu_id={menu_id}'`
        let kpi_action = res
            .get_mut("kpi_action")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("_get_kpi_custom_settings: KeyError: 'kpi_action'"))?;
        kpi_action.insert(
            "kpi_account_total_revenue".to_string(),
            Value::from(format!("account.action_move_out_invoice_type?menu_id={menu_id}")),
        );
        // `res['kpi_sequence']['kpi_account_total_revenue'] = 5500`
        let kpi_sequence = res
            .get_mut("kpi_sequence")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| OdooError::internal("_get_kpi_custom_settings: KeyError: 'kpi_sequence'"))?;
        kpi_sequence.insert("kpi_account_total_revenue".to_string(), v!(5500));
        Ok(Ret::Value(Value::Object(res)))
    }
}

/// The ids a dynamic-call value stands for (an id, a list of ids or a falsy
/// value).
fn ids_of_value(value: &Value) -> Vec<i64> {
    match value {
        Value::Int(id) => vec![*id],
        items @ (Value::Array(_) | Value::Tuple(_)) => items
            .as_slice()
            .map(|items| items.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The dict a dynamic call returned.
fn ret_value_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(DigestDigest)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_fields_and_methods_match_the_python_extension() {
        let def = DigestDigest;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["digest.digest".to_string()]);
        // kpi_account_total_revenue = fields.Boolean('Revenue')
        // kpi_account_total_revenue_value = fields.Monetary(compute=...)
        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["kpi_account_total_revenue", "kpi_account_total_revenue_value"]);
        let kpi = fields.iter().find(|f| f.name == "kpi_account_total_revenue").unwrap();
        assert_eq!(kpi.string.as_deref(), Some("Revenue"));
        let value = fields.iter().find(|f| f.name == "kpi_account_total_revenue_value").unwrap();
        assert_eq!(value.ty, odoo_orm::fields::FieldType::Monetary);
        // the compute method and the settings hook are registered
        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec!["_compute_kpi_account_total_revenue_value", "_get_kpi_custom_settings"],
        );
    }

    #[tokio::test]
    async fn test_compute_negates_the_income_balance_per_company() {
        // The row parsing of the KPI compute: one (company_id, balance:sum)
        // tuple per company, missing companies read as 0, the balance negated.
        let rows = v!([v!([v!(1), v!(1500.0)]), v!([v!(2), v!(-250.0)])]);
        let mut total_per_companies: Vec<(Value, f64)> = Vec::new();
        for row in rows.as_slice().unwrap_or_default() {
            let row = row.as_slice().unwrap();
            total_per_companies.push((row[0].clone(), row[1].to_f64().unwrap_or(0.0)));
        }
        let total_of = |company_id: Value| {
            total_per_companies
                .iter()
                .find(|(key, _)| key == &company_id)
                .map(|(_, total)| *total)
                .unwrap_or(0.0)
        };
        // `record.kpi_account_total_revenue_value = -total_per_companies.get(company, 0)`
        assert_eq!(Value::from(-total_of(v!(1))), v!(-1500.0));
        assert_eq!(Value::from(-total_of(v!(2))), v!(250.0));
        // an absent company key reads as 0 (dict.get(company, 0))
        assert_eq!(Value::from(-total_of(v!(3))).to_f64(), Some(0.0));
    }
}
