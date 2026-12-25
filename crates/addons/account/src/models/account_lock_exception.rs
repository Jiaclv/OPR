//! Port of `odoo/addons/account/models/account_lock_exception.py` (unit
//! account-mdl-account_lock_exception): `AccountLock_Exception`
//! (`account.lock_exception`), the temporary lock-date exceptions granted to
//! an adviser on a company.
//!
//! The Python class attribute
//! `_company_id_end_datetime_idx = models.Index("(company_id, user_id,
//! end_datetime) WHERE active IS TRUE")` (line 98) has no slot in the port's
//! `ModelDef` yet (only `_sql_constraints` are collected as table objects);
//! the definition is recorded in the unit status file for the integrator.

use std::collections::BTreeSet;
use std::sync::Arc;

use chrono::NaiveDate;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::misc::{format_datetime, LangInfo};

// ---------------------------------------------------------------------------
// Module constants and helpers
// ---------------------------------------------------------------------------

/// `SOFT_LOCK_DATE_FIELDS` (`account/models/company.py:60`): the company lock
/// date fields an exception can change — the canonical constant of
/// `crate::models::company`.
pub use crate::models::company::SOFT_LOCK_DATE_FIELDS;

/// Python `date.max` (`datetime.date`): the sentinel of the computed lock-date
/// fields for the fields the exception does not change ("the maximal date").
fn date_max() -> NaiveDate {
    NaiveDate::from_ymd_opt(9999, 12, 31).expect("date.max is representable")
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value) — recordsets travel through dynamic calls as ids (ORM
/// design §14).
fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The value of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids).
fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => {
            Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())
        }
    }
}

/// The recordset of a `Ret` known to carry one (`create`-like results).
fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The `SelectionSpec` of a static list of `(value, label)` pairs.
fn selection_pairs(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(pairs.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect())
}

/// The error Python reaches when a search method of this model returns
/// `NotImplemented`: the domain machinery tries the inverse operator, fails
/// too, and raises this `UserError` (`orm/domains.py:1112`). The port raises
/// it directly (the fallback machinery is not ported yet).
fn unsupported_operator(field: &str, operator: &str, value: &Value) -> OdooError {
    OdooError::user(format!(
        "Unsupported operator on field '{field}' of model 'account.lock_exception' in ('{field}', '{operator}', {})",
        value.py_repr()
    ))
}

// ---------------------------------------------------------------------------
// `AccountLock_Exception` (account_lock_exception.py:11)
// ---------------------------------------------------------------------------

/// `account.lock_exception`: a temporary exception that moves a company's
/// lock date forward for one user — or for everyone when `user_id` is empty.
pub struct AccountLockException;

impl ModelDef for AccountLockException {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.lock_exception")             // _name
            .description("Account Lock Exception")            // _description
            // `_company_id_end_datetime_idx = models.Index(...)`
            // (account_lock_exception.py:98); the SQL object name is the
            // attribute without its leading underscore (`TableObject.__set_name__`)
            .index(odoo_orm::table_objects::TableObject::index(
                "company_id_end_datetime_idx",
                "(company_id, user_id, end_datetime) WHERE active IS TRUE",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::boolean("active").string("Active").default(v!(true)),
            FieldDef::selection("state", selection_pairs(&[
                ("active", "Active"),
                ("revoked", "Revoked"),
                ("expired", "Expired"),
            ])).string("State")
                .compute("_compute_state")
                .search("_search_state"),
            FieldDef::many2one("company_id", "res.company").string("Company")
                .required(true)
                .readonly(true)
                .default("_default_company_id"),
            // An exception w/o user_id is an exception for everyone
            FieldDef::many2one("user_id", "res.users").string("User")
                .default("_default_user_id"),
            FieldDef::char("reason").string("Reason"),
            // An exception without `end_datetime` is valid forever
            FieldDef::datetime("end_datetime").string("End Date"),
            // The changed lock date
            FieldDef::selection("lock_date_field", selection_pairs(&[
                ("fiscalyear_lock_date", "Global Lock Date"),
                ("tax_lock_date", "Tax Return Lock Date"),
                ("sale_lock_date", "Sales Lock Date"),
                ("purchase_lock_date", "Purchase Lock Date"),
            ])).string("Lock Date Field")
                .required(true)
                .help("Technical field identifying the changed lock date"),
            FieldDef::date("lock_date").string("Changed Lock Date")
                .help("Technical field giving the date the lock date was changed to."),
            FieldDef::date("company_lock_date").string("Original Lock Date")
                .copy(false)
                .help("Technical field giving the date the company lock date at the time the exception was created."),
            // (Non-stored) computed lock date fields; c.f. res.company
            FieldDef::date("fiscalyear_lock_date").string("Global Lock Date")
                .compute("_compute_lock_dates")
                .search("_search_fiscalyear_lock_date")
                .help("The date the Global Lock Date is set to by this exception. If the lock date is not changed it is set to the maximal date."),
            FieldDef::date("tax_lock_date").string("Tax Return Lock Date")
                .compute("_compute_lock_dates")
                .search("_search_tax_lock_date")
                .help("The date the Tax Lock Date is set to by this exception. If the lock date is not changed it is set to the maximal date."),
            FieldDef::date("sale_lock_date").string("Sales Lock Date")
                .compute("_compute_lock_dates")
                .search("_search_sale_lock_date")
                .help("The date the Sale Lock Date is set to by this exception. If the lock date is not changed it is set to the maximal date."),
            FieldDef::date("purchase_lock_date").string("Purchase Lock Date")
                .compute("_compute_lock_dates")
                .search("_search_purchase_lock_date")
                .help("The date the Purchase Lock Date is set to by this exception. If the lock date is not changed it is set to the maximal date."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_display_name", _compute_display_name),
            Method::new("_compute_state", _compute_state).depends(&["active", "end_datetime"]),
            Method::new("_compute_lock_dates", _compute_lock_dates).depends(&["lock_date_field", "lock_date"]),
            Method::new("_search_state", _search_state),
            Method::new("_search_lock_date", _search_lock_date),
            Method::new("_search_fiscalyear_lock_date", _search_fiscalyear_lock_date),
            Method::new("_search_tax_lock_date", _search_tax_lock_date),
            Method::new("_search_sale_lock_date", _search_sale_lock_date),
            Method::new("_search_purchase_lock_date", _search_purchase_lock_date),
            Method::new("_invalidate_affected_user_lock_dates", _invalidate_affected_user_lock_dates),
            Method::new("create", create).create_multi(),
            Method::new("copy", copy),
            Method::new("_recreate", _recreate),
            Method::new("action_revoke", action_revoke),
            Method::new("_get_active_exceptions_domain", _get_active_exceptions_domain).model(),
            Method::new("_get_audit_trail_during_exception_domain", _get_audit_trail_during_exception_domain),
            Method::new("action_show_audit_trail_during_exception", action_show_audit_trail_during_exception),
            Method::new("_default_company_id", _default_company_id).model(),
            Method::new("_default_user_id", _default_user_id).model(),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountLockException)]
}

// ---------------------------------------------------------------------------
// Computed fields (account_lock_exception.py:100-121)
// ---------------------------------------------------------------------------

method! {
    /// `_compute_display_name()` (account_lock_exception.py:100).
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let id = record.id()?.to_value();
            record.set("display_name", format!("Lock Date Exception {id}")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_state()` (account_lock_exception.py:105): `revoked` when the
    /// exception was deactivated, `expired` once `end_datetime` has passed,
    /// `active` otherwise.
    pub async fn _compute_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let now = recs.env().cr().now().await?;
        for record in recs.iter() {
            let state = if !record.get("active").await?.is_truthy() {
                v!("revoked")
            } else {
                let end_datetime = record.get("end_datetime").await?;
                // `record.end_datetime and record.end_datetime < self.env.cr.now()`
                if end_datetime.is_truthy() && end_datetime.as_datetime().is_some_and(|end| end < now) {
                    v!("expired")
                } else {
                    v!("active")
                }
            };
            record.set("state", state).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_lock_dates()` (account_lock_exception.py:115): each computed
    /// lock date field is the changed date on the field the exception changes,
    /// and `date.max` ("no change") on the others.
    pub async fn _compute_lock_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for exception in recs.iter() {
            let lock_date_field = exception.get("lock_date_field").await?;
            let lock_date_field = lock_date_field.to_string();
            let lock_date = exception.get("lock_date").await?;
            for field in SOFT_LOCK_DATE_FIELDS {
                // `exception[field] = exception.lock_date`
                let value = if *field == lock_date_field {
                    lock_date.clone()
                } else {
                    Value::from(date_max())
                };
                exception.set(field, value).await?;
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Search helpers (account_lock_exception.py:123-156)
// ---------------------------------------------------------------------------

method! {
    /// `_search_state(operator, value)` (account_lock_exception.py:123): the
    /// state as a domain on `active` and `end_datetime`. Only the `'in'`
    /// operator is supported (Python returns `NotImplemented` for the others).
    pub async fn _search_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if operator != "in" {
            return Err(unsupported_operator("state", &operator, &value));
        }
        let now = recs.env().cr().now().await?;
        let states = value.as_slice().unwrap_or_default();
        let contains = |state: &str| states.iter().any(|item| item.as_str() == Some(state));
        let mut domain = Domain::false_();                                  // Domain.FALSE
        if contains("revoked") {
            domain = domain.or_(Domain::leaf(&v!("active"), &v!("="), &v!(false))?);
        }
        if contains("expired") {
            domain = domain.or_(
                Domain::leaf(&v!("active"), &v!("="), &v!(true))?
                    .and_(Domain::leaf(&v!("end_datetime"), &v!("<"), &Value::from(now))?),
            );
        }
        if contains("active") {
            domain = domain.or_(
                Domain::leaf(&v!("active"), &v!("="), &v!(true))?.and_(
                    Domain::leaf(&v!("end_datetime"), &v!("="), &v!(false))?
                        .or_(Domain::leaf(&v!("end_datetime"), &v!(">="), &Value::from(now))?),
                ),
            );
        }
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_search_lock_date(field, operator, value)` (account_lock_exception.py:136):
    /// the exceptions that change `field` to a date before (or at) `value` —
    /// the ones whose computed lock date differs from the company's. Only the
    /// `<` and `<=` operators are supported (Python returns `NotImplemented`
    /// for the others).
    pub async fn _search_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: Value = p.get("field", Value::Null)?;
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if !matches!(operator.as_str(), "<" | "<=") || !value.is_truthy() {
            return Err(unsupported_operator(&field.to_string(), &operator, &value));
        }
        let field = field.to_string();
        Ok(Ret::Value(v!([
            "&",
            v!(["lock_date_field", "=", field]),
            "|",
            v!(["lock_date", "=", false]),
            v!(["lock_date", operator, value]),
        ])))
    }
}

method! {
    /// `_search_fiscalyear_lock_date(operator, value)` (account_lock_exception.py:146).
    pub async fn _search_fiscalyear_lock_date(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: Value = p.get("operator", Value::Null)?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        _search_lock_date(recs, &[v!("fiscalyear_lock_date"), operator, value], &Object::new(), cx).await
    }
}

method! {
    /// `_search_tax_lock_date(operator, value)` (account_lock_exception.py:149).
    pub async fn _search_tax_lock_date(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: Value = p.get("operator", Value::Null)?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        _search_lock_date(recs, &[v!("tax_lock_date"), operator, value], &Object::new(), cx).await
    }
}

method! {
    /// `_search_sale_lock_date(operator, value)` (account_lock_exception.py:152).
    pub async fn _search_sale_lock_date(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: Value = p.get("operator", Value::Null)?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        _search_lock_date(recs, &[v!("sale_lock_date"), operator, value], &Object::new(), cx).await
    }
}

method! {
    /// `_search_purchase_lock_date(operator, value)` (account_lock_exception.py:155).
    pub async fn _search_purchase_lock_date(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: Value = p.get("operator", Value::Null)?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        _search_lock_date(recs, &[v!("purchase_lock_date"), operator, value], &Object::new(), cx).await
    }
}

// ---------------------------------------------------------------------------
// Cache invalidation (account_lock_exception.py:158)
// ---------------------------------------------------------------------------

method! {
    /// `_invalidate_affected_user_lock_dates()` (account_lock_exception.py:158):
    /// the `user_<field>` caches of the companies of `self` are stale.
    pub async fn _invalidate_affected_user_lock_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: a set comprehension — the fnames order is not significant,
        // the port uses a sorted set for determinism
        let mut affected_lock_date_fields = BTreeSet::new();
        for exception in recs.iter() {
            affected_lock_date_fields.insert(exception.get("lock_date_field").await?.to_string());
        }
        let fnames: Vec<Value> = affected_lock_date_fields
            .iter()
            .map(|field| Value::from(format!("user_{field}")))
            .collect();
        // `self.env['res.company'].invalidate_model(fnames=[...])`
        recs.model("res.company")
            .call("invalidate_model", &[], &vals!{"fnames": Value::from_vec(fnames)})
            .await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// create / copy / _recreate (account_lock_exception.py:164-227)
// ---------------------------------------------------------------------------

/// The create-vals preprocessing (account_lock_exception.py:172-183):
/// 1. Parse lock date arguments — e.g. to create an exception for
///    `'fiscalyear_lock_date'` to `'2024-01-01'` put
///    `{'fiscalyear_lock_date': '2024-01-01'}` in the create vals. The same
///    thing works for all other fields in `SOFT_LOCK_DATE_FIELDS`.
/// 2. Fetch the company lock date into `company_lock_date`.
async fn prepare_create_vals(recs: &Records, vals_list: &mut [Object]) -> OdooResult<()> {
    for vals in vals_list {
        if !vals.contains_key("lock_date") || !vals.contains_key("lock_date_field") {
            // Use vals[field] (for field in SOFT_LOCK_DATE_FIELDS) to init the data
            let changed_fields: Vec<&str> = SOFT_LOCK_DATE_FIELDS
                .iter()
                .copied()
                .filter(|field| vals.contains_key(*field))
                .collect();
            if changed_fields.len() != 1 {
                return Err(OdooError::validation(
                    "A single exception must change exactly one lock date field.",
                ));
            }
            let field = changed_fields[0];
            // `vals['lock_date_field'] = field; vals['lock_date'] = vals.pop(field)`
            let lock_date = vals.get(field).cloned().unwrap_or(Value::Bool(false));
            vals.shift_remove(field);
            vals.insert("lock_date_field".into(), Value::from(field));
            vals.insert("lock_date".into(), lock_date);
        }
        // `self.env['res.company'].browse(vals.get('company_id', self.env.company.id))`
        let company_id = match vals.get("company_id") {
            Some(value) => value.clone(),
            None => recs.env().company().await?.id()?.to_value(),
        };
        let company = recs.model("res.company").browse(ids_of_value(&company_id));
        if !vals.contains_key("company_lock_date") {
            // `vals['company_lock_date'] = company[vals['lock_date_field']]`
            let field_name = vals.get("lock_date_field").cloned().unwrap_or(Value::Bool(false));
            let company_lock_date = company.get(&field_name.to_string()).await?;
            vals.insert("company_lock_date".into(), company_lock_date);
        }
    }
    Ok(())
}

method! {
    /// `create(vals_list)` (account_lock_exception.py:165),
    /// `@api.model_create_multi`: preprocess the vals, create the exceptions,
    /// track the lock date change on the company chatter and invalidate the
    /// `user_*` caches of the affected companies.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // backward compatibility: `vals_list` may be a dictionary
        let mut vals_list: Vec<Object> = match vals_list {
            Value::Object(_) => vec![Object::from_value(&vals_list)?],
            _ => {
                let items = Vec::<Value>::from_value(&vals_list)?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in items {
                    vals_list.push(Object::from_value(&item)?);
                }
                vals_list
            }
        };
        prepare_create_vals(recs, &mut vals_list).await?;

        // `exceptions = super().create(vals_list)`
        let vals_list = Value::from_vec(vals_list.into_iter().map(Value::Object).collect::<Vec<Value>>());
        let exceptions = ret_records(cx.call_super(recs, &[vals_list], kwargs).await?, "create")?;

        // Log the creation of the exception and the changed field on the company chatter
        for exception in exceptions.iter() {
            let company = exception.recs("company_id").await?;

            // Create tracking values to display the lock date change in the chatter
            let field_name = exception.get("lock_date_field").await?;
            let field_name = field_name.to_string();

            // In case there is no explicit end datetime "forever" is implied by not
            // mentioning an end datetime
            let end_datetime = exception.get("end_datetime").await?;
            let end_datetime_string = if end_datetime.is_truthy() {
                // `format_datetime(self.env, ...)`: the port resolves the lang as
                // en_US (the translations are data, see the status file)
                let lang = LangInfo::default_en_us();
                format!(" valid until {}", format_datetime(&end_datetime, None, "medium", &lang)?)
            } else {
                String::new()
            };
            let reason = exception.get("reason").await?;
            let reason_string = if reason.is_truthy() {
                format!(" for '{}'", reason.to_string())
            } else {
                String::new()
            };
            let user = exception.get("user_id").await?;
            let user_display = if user.is_truthy() {
                exception.recs("user_id").await?.get("display_name").await?.to_string()
            } else {
                "everyone".to_string()
            };
            // `exception._get_html_link(title=_("Exception"))`
            let exception_link = into_value(
                exception
                    .call("_get_html_link", &[], &vals!{"title": v!("Exception")})
                    .await?,
            )
            .to_string();
            let company_chatter_message =
                format!("{exception_link} for {user_display}{end_datetime_string}{reason_string}.");
            // `company._track_add({company.id: {field_name: company[field_name]}},
            //                      end_values={company.id: {field_name: exception.lock_date}},
            //                      body=company_chatter_message)`
            let company_id = company.id()?.to_value();
            let mut initial_values = Object::new();
            let mut initial = Object::new();
            initial.insert(field_name.clone(), company.get(&field_name).await?);
            initial_values.insert(company_id.to_string(), Value::Object(initial));
            let mut end_values = Object::new();
            let mut end = Object::new();
            end.insert(field_name.clone(), exception.get("lock_date").await?);
            end_values.insert(company_id.to_string(), Value::Object(end));
            company
                .call(
                    "_track_add",
                    &[Value::Object(initial_values)],
                    &vals!{
                        "end_values": Value::Object(end_values),
                        "body": company_chatter_message,
                    },
                )
                .await?;
        }

        exceptions.call("_invalidate_affected_user_lock_dates", &[], &Object::new()).await?;
        Ok(Ret::Records(exceptions))
    }
}

method! {
    /// `copy(default=None)` (account_lock_exception.py:213): duplicating a
    /// lock date exception is refused.
    pub async fn copy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _default: Value = p.get("default", Value::Null)?;
        p.done()?;
        Err(OdooError::user("You cannot duplicate a Lock Date Exception."))
    }
}

method! {
    /// `_recreate()` (account_lock_exception.py:216):
    ///
    /// 1. Copy all exceptions in self but update the company lock date.
    /// 2. Revoke all exceptions in self.
    /// 3. Return the new records from step 1.
    pub async fn _recreate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.is_empty() {
            return Ok(Ret::Records(recs.model("account.lock_exception")));
        }
        let copied = recs.with_context(vals! {"active_test": false});
        let vals_list: Vec<Value> = match copied.call("copy_data", &[], &Object::new()).await? {
            Ret::Value(Value::Array(items)) => items,
            Ret::Value(_) | Ret::None => Vec::new(),
            Ret::Records(_) => {
                return Err(OdooError::internal("copy_data() did not return a list of vals"));
            }
        };
        // `self.create(vals_list)`: the (overridden) create
        let new_records = ret_records(
            recs.call("create", &[Value::from_vec(vals_list)], &Object::new()).await?,
            "create",
        )?;
        recs.sudo(true).call("action_revoke", &[], &Object::new()).await?;
        Ok(Ret::Records(new_records))
    }
}

// ---------------------------------------------------------------------------
// Actions (account_lock_exception.py:229-280)
// ---------------------------------------------------------------------------

method! {
    /// `action_revoke()` (account_lock_exception.py:229): revokes an active
    /// exception. Only advisers (or the superuser) may revoke.
    pub async fn action_revoke(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.env.user.has_group('account.group_account_manager') and not self.env.su`
        let is_manager = into_value(
            recs.env()
                .user()
                .call("has_group", &[v!("account.group_account_manager")], &Object::new())
                .await?,
        )
        .is_truthy();
        if !is_manager && !recs.env().su() {
            return Err(OdooError::user(
                "You cannot revoke Lock Date Exceptions. Ask someone with the 'Adviser' role.",
            ));
        }
        for record in recs.iter() {
            if record.get("state").await? == v!("active") {
                let record_sudo = record.sudo(true);
                record_sudo.set("active", false).await?;
                // `record_sudo.end_datetime = fields.Datetime.now()`
                record_sudo.set("end_datetime", odoo_orm::fields_temporal::datetime_now()).await?;
                record.call("_invalidate_affected_user_lock_dates", &[], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_active_exceptions_domain(company, soft_lock_date_fields)`
    /// (account_lock_exception.py:241), `@api.model`: the exceptions that move
    /// one of `soft_lock_date_fields` to a date before the company's current
    /// value, are of `company` and are still active (the `state` condition
    /// checks the datetime).
    pub async fn _get_active_exceptions_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Null)?;
        let soft_lock_date_fields: Vec<Value> = p.get("soft_lock_date_fields", Vec::new())?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        // `Domain.OR(Domain(field, '<', company[field]) for ... if company[field])`
        let mut branches = Vec::new();
        for field in &soft_lock_date_fields {
            let field_name = field.to_string();
            let value = company.get(&field_name).await?;
            if value.is_truthy() {
                branches.push(Domain::leaf(&Value::from(field_name.as_str()), &Value::from("<"), &value)?);
            }
        }
        let domain = Domain::or_all(branches)
            .and_(Domain::leaf(&v!("company_id"), &v!("="), &company.id()?.to_value())?)
            .and_(Domain::leaf(&v!("state"), &v!("="), &v!("active"))?); // checks the datetime
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_audit_trail_during_exception_domain()` (account_lock_exception.py:252):
    /// the audit-trail messages written on the company since the exception
    /// began, restricted to the accounting dates the exception uncovered.
    pub async fn _get_audit_trail_during_exception_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let mut domain = vec![
            v!(["account_audit_log_move_id.company_id", "child_of", recs.recs("company_id").await?.id()?.to_value()]),
            v!(["create_date", ">=", recs.get("create_date").await?]),
        ];
        if recs.get("user_id").await?.is_truthy() {
            let partner_id = recs.recs("user_id").await?.recs("partner_id").await?.id()?.to_value();
            domain.push(v!(["author_id", "=", partner_id]));
        }

        // Add restrictions on the accounting date to avoid unnecessary entries
        let min_date = recs.get("lock_date").await?;
        if min_date.is_truthy() {
            domain.push(v!(["account_audit_log_move_id.date", ">=", min_date]));
        }
        let max_date = recs.get("company_lock_date").await?;
        if max_date.is_truthy() {
            domain.push(v!(["account_audit_log_move_id.date", "<=", max_date]));
        }
        Ok(Ret::Value(Value::from_vec(domain)))
    }
}

method! {
    /// `action_show_audit_trail_during_exception()` (account_lock_exception.py:271):
    /// open the audit trail (`mail.message` list view) of the messages written
    /// during the exception.
    pub async fn action_show_audit_trail_during_exception(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `self.env.ref('account.view_message_tree_audit_log').id`
        let view = recs
            .env()
            .ref_("account.view_message_tree_audit_log", true)
            .await?
            .ok_or_else(|| OdooError::missing("No matching record found for external id 'account.view_message_tree_audit_log'"))?;
        let domain = recs
            .call("_get_audit_trail_during_exception_domain", &[], &Object::new())
            .await?;
        Ok(Ret::Value(v!({
            "name": "Audit Trail",                    // self.env._("Audit Trail")
            "type": "ir.actions.act_window",
            "res_model": "mail.message",
            "view_id": view.id()?.to_value(),
            "view_mode": "list",
            "domain": into_value(domain),
        })))
    }
}

// ---------------------------------------------------------------------------
// Field defaults (`default=lambda self: ...`)
// ---------------------------------------------------------------------------

method! {
    /// `_default_company_id()` (`default=lambda self: self.env.company`,
    /// account_lock_exception.py:34).
    pub async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let id = match company.id() {
            Ok(id) => id.to_value(),
            // an empty recordset reads as False in Python
            Err(_) => null,
        };
        Ok(Ret::Value(id))
    }
}

method! {
    /// `_default_user_id()` (`default=lambda self: self.env.user`,
    /// account_lock_exception.py:40).
    pub async fn _default_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let user = recs.env().user();
        let id = match user.id() {
            Ok(id) => id.to_value(),
            // an empty recordset reads as False in Python
            Err(_) => null,
        };
        Ok(Ret::Value(id))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::MethodSpec;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    use super::*;

    /// Set a field up on its model (`Field._setup_attrs__`), like the registry
    /// composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the method chains: the methods of this unit first (most
    /// derived), then the base methods — like the registry composition.
    fn install_methods(class: &mut ModelClass) {
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in AccountLockException.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
    }

    /// The log-access magic fields every real model has (`create_uid`,
    /// `create_date`, `write_uid`, `write_date`) — the cache machinery needs
    /// them on the fixtures.
    fn magic_fields() -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("create_uid", "res.users"),
            FieldDef::datetime("create_date"),
            FieldDef::many2one("write_uid", "res.users"),
            FieldDef::datetime("write_date"),
        ]
    }

    /// The `account.lock_exception` class, with the magic fields the tests read.
    fn lock_exception_class() -> ModelClass {
        let mut class = ModelClass::new("account.lock_exception", AccountLockException.meta());
        let mut fields = AccountLockException.fields();
        fields.push(FieldDef::id());
        fields.push(FieldDef::char("display_name"));
        fields.extend(magic_fields());
        for field in fields {
            class.fields.insert(field.name.clone(), defined("account.lock_exception", field));
        }
        install_methods(&mut class);
        class
    }

    /// A minimal `res.company` with the lock date fields.
    fn company_class() -> ModelClass {
        let mut class = ModelClass::new("res.company", ModelMeta::new("res.company"));
        let mut fields = vec![
            FieldDef::id(),
            FieldDef::char("display_name"),
            FieldDef::date("fiscalyear_lock_date"),
            FieldDef::date("tax_lock_date"),
            FieldDef::date("sale_lock_date"),
            FieldDef::date("purchase_lock_date"),
        ];
        fields.extend(magic_fields());
        for field in fields {
            class.fields.insert(field.name.clone(), defined("res.company", field));
        }
        install_methods(&mut class);
        class
    }

    /// A minimal `res.users` with the partner link, and `res.partner`.
    fn users_class() -> ModelClass {
        let mut class = ModelClass::new("res.users", ModelMeta::new("res.users"));
        let mut fields = vec![
            FieldDef::id(),
            FieldDef::char("display_name"),
            FieldDef::many2one("partner_id", "res.partner"),
        ];
        fields.extend(magic_fields());
        for field in fields {
            class.fields.insert(field.name.clone(), defined("res.users", field));
        }
        install_methods(&mut class);
        class
    }

    fn partner_class() -> ModelClass {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        let mut fields = vec![FieldDef::id(), FieldDef::char("name")];
        fields.extend(magic_fields());
        for field in fields {
            class.fields.insert(field.name.clone(), defined("res.partner", field));
        }
        install_methods(&mut class);
        class
    }

    fn test_registry() -> (Arc<Registry>, Arc<ModelClass>) {
        let mut registry = Registry::init("lock_exception_test_db", Vec::new());
        let class = Arc::new(lock_exception_class());
        registry.set_model("account.lock_exception", Arc::clone(&class));
        registry.set_model("res.company", Arc::new(company_class()));
        registry.set_model("res.users", Arc::new(users_class()));
        registry.set_model("res.partner", Arc::new(partner_class()));
        (Arc::new(registry), class)
    }

    /// A null-cursor environment: every statement succeeds and queries return
    /// no rows, so the tests exercise the control flow (`cr.now()` included).
    fn null_env() -> (Environment, Arc<ModelClass>) {
        let (registry, class) = test_registry();
        (Environment::null_cursor(registry), class)
    }

    #[test]
    fn test_soft_lock_date_fields_match_company_py() {
        // `SOFT_LOCK_DATE_FIELDS` (account/models/company.py:60-61)
        assert_eq!(
            SOFT_LOCK_DATE_FIELDS,
            &["fiscalyear_lock_date", "tax_lock_date", "sale_lock_date", "purchase_lock_date"],
        );
    }

    #[test]
    fn test_date_max_is_the_python_sentinel() {
        // Python `date.max` is December 31st, 9999
        assert_eq!(date_max(), NaiveDate::from_ymd_opt(9999, 12, 31).unwrap());
    }

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = AccountLockException;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("account.lock_exception"));
        assert_eq!(meta.description.as_deref(), Some("Account Lock Exception"));
    }

    #[test]
    fn test_fields_match_the_python_order() {
        let names: Vec<String> = AccountLockException.fields().into_iter().map(|f| f.name).collect();
        assert_eq!(
            names,
            vec![
                "active", "state", "company_id", "user_id", "reason", "end_datetime",
                "lock_date_field", "lock_date", "company_lock_date", "fiscalyear_lock_date",
                "tax_lock_date", "sale_lock_date", "purchase_lock_date",
            ]
        );
        let fields = AccountLockException.fields();
        // `active`: Boolean, default True
        let active = fields.iter().find(|f| f.name == "active").unwrap();
        assert_eq!(active.ty, odoo_orm::fields::FieldType::Boolean);
        // `company_lock_date`: `copy=False`
        let company_lock_date = fields.iter().find(|f| f.name == "company_lock_date").unwrap();
        assert_eq!(company_lock_date.copy, Some(false));
        // `state`: computed with a search function, no store
        let state = fields.iter().find(|f| f.name == "state").unwrap();
        assert_eq!(state.compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_state"));
        assert_eq!(state.search.as_ref().and_then(MethodSpec::as_name), Some("_search_state"));
        assert_eq!(state.store, None);
    }

    #[test]
    fn test_methods_are_registered_in_the_python_order() {
        let methods = AccountLockException.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_display_name",
                "_compute_state",
                "_compute_lock_dates",
                "_search_state",
                "_search_lock_date",
                "_search_fiscalyear_lock_date",
                "_search_tax_lock_date",
                "_search_sale_lock_date",
                "_search_purchase_lock_date",
                "_invalidate_affected_user_lock_dates",
                "create",
                "copy",
                "_recreate",
                "action_revoke",
                "_get_active_exceptions_domain",
                "_get_audit_trail_during_exception_domain",
                "action_show_audit_trail_during_exception",
                "_default_company_id",
                "_default_user_id",
            ]
        );
        // the decorator metadata
        let create = methods.iter().find(|m| m.name == "create").unwrap();
        assert!(create.flags.create_multi); // @api.model_create_multi
        let state = methods.iter().find(|m| m.name == "_compute_state").unwrap();
        assert_eq!(state.flags.depends, vec!["active".to_string(), "end_datetime".to_string()]);
        let lock_dates = methods.iter().find(|m| m.name == "_compute_lock_dates").unwrap();
        assert_eq!(
            lock_dates.flags.depends,
            vec!["lock_date_field".to_string(), "lock_date".to_string()]
        );
        let domain_method = methods.iter().find(|m| m.name == "_get_active_exceptions_domain").unwrap();
        assert!(domain_method.flags.model); // @api.model
        let defaults: Vec<&str> = methods
            .iter()
            .filter(|m| m.flags.model && !m.flags.create_multi) // @api.model_create_multi forwards @api.model
            .map(|m| m.name)
            .collect();
        assert_eq!(
            defaults,
            vec!["_get_active_exceptions_domain", "_default_company_id", "_default_user_id"]
        );
    }

    #[test]
    fn test_defs_lists_the_class() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("account.lock_exception"));
    }

    #[tokio::test]
    async fn test_search_state_domains() {
        let (env, class) = null_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        let now = env.cr().now().await.unwrap();
        // the three states: the domain Python builds from Domain.FALSE with |=
        let ret = recs
            .call("_search_state", &[v!("in"), v!(["revoked", "expired", "active"])], &Object::new())
            .await
            .unwrap();
        let expected = Domain::false_()
            .or_(Domain::leaf(&v!("active"), &v!("="), &v!(false)).unwrap())
            .or_(
                Domain::leaf(&v!("active"), &v!("="), &v!(true)).unwrap().and_(
                    Domain::leaf(&v!("end_datetime"), &v!("<"), &Value::from(now)).unwrap(),
                ),
            )
            .or_(
                Domain::leaf(&v!("active"), &v!("="), &v!(true)).unwrap().and_(
                    Domain::leaf(&v!("end_datetime"), &v!("="), &v!(false)).unwrap().or_(
                        Domain::leaf(&v!("end_datetime"), &v!(">="), &Value::from(now)).unwrap(),
                    ),
                ),
            );
        assert_eq!(Value::from_vec(expected.iter_legacy()), into_value(ret));
        // a single state: the FALSE seed absorbs
        let ret = recs.call("_search_state", &[v!("in"), v!(["revoked"])], &Object::new()).await.unwrap();
        let expected = Domain::false_()
            .or_(Domain::leaf(&v!("active"), &v!("="), &v!(false)).unwrap());
        assert_eq!(Value::from_vec(expected.iter_legacy()), into_value(ret));
        // no state at all: the domain stays FALSE
        let ret = recs.call("_search_state", &[v!("in"), v!([])], &Object::new()).await.unwrap();
        assert_eq!(Value::from_vec(Domain::false_().iter_legacy()), into_value(ret));
    }

    #[tokio::test]
    async fn test_search_state_rejects_other_operators() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        // Python returns NotImplemented; the domain machinery raises UserError
        let err = recs
            .call("_search_state", &[v!("!="), v!(["active"])], &Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Unsupported operator"), "{err}");
    }

    #[tokio::test]
    async fn test_search_lock_date_domain() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let ret = recs
            .call("_search_lock_date", &[v!("fiscalyear_lock_date"), v!("<"), v!("2024-01-01")], &Object::new())
            .await
            .unwrap();
        assert_eq!(
            into_value(ret),
            v!([
                "&",
                v!(["lock_date_field", "=", "fiscalyear_lock_date"]),
                "|",
                v!(["lock_date", "=", false]),
                v!(["lock_date", "<", "2024-01-01"]),
            ])
        );
        // unsupported operator: Python returns NotImplemented
        let err = recs
            .call("_search_lock_date", &[v!("fiscalyear_lock_date"), v!(">"), v!("2024-01-01")], &Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Unsupported operator"), "{err}");
        // falsy value: same
        let err = recs
            .call("_search_lock_date", &[v!("sale_lock_date"), v!("<="), v!(false)], &Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Unsupported operator"), "{err}");
    }

    #[tokio::test]
    async fn test_search_lock_date_wrappers_pass_the_field() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        for (name, field) in [
            ("_search_fiscalyear_lock_date", "fiscalyear_lock_date"),
            ("_search_tax_lock_date", "tax_lock_date"),
            ("_search_sale_lock_date", "sale_lock_date"),
            ("_search_purchase_lock_date", "purchase_lock_date"),
        ] {
            let ret = recs.call(name, &[v!("<="), v!("2030-01-01")], &Object::new()).await.unwrap();
            let items = into_value(ret).as_slice().unwrap().to_vec();
            // `['&', ('lock_date_field', '=', field), '|', ...]`
            assert_eq!(items[0], v!("&"), "{name}");
            assert_eq!(items[1], v!(["lock_date_field", "=", field]), "{name}");
        }
    }

    #[tokio::test]
    async fn test_get_active_exceptions_domain() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let company = recs.model("res.company").browse(vec![Id::Db(1)]);
        // the company has a fiscalyear lock date; the other fields are empty
        company
            .set("fiscalyear_lock_date", Value::from(NaiveDate::from_ymd_opt(2024, 1, 1).unwrap()))
            .await
            .unwrap();
        for field in ["tax_lock_date", "sale_lock_date", "purchase_lock_date"] {
            company.set(field, Value::Bool(false)).await.unwrap();
        }
        let ret = recs
            .call(
                "_get_active_exceptions_domain",
                &[company.id().unwrap().to_value(), v!(["fiscalyear_lock_date", "tax_lock_date"])],
                &Object::new(),
            )
            .await
            .unwrap();
        let current = company.get("fiscalyear_lock_date").await.unwrap();
        let expected = Domain::leaf(&v!("fiscalyear_lock_date"), &v!("<"), &current).unwrap()
            .and_(Domain::leaf(&v!("company_id"), &v!("="), &v!(1)).unwrap())
            .and_(Domain::leaf(&v!("state"), &v!("="), &v!("active")).unwrap());
        assert_eq!(Value::from_vec(expected.iter_legacy()), into_value(ret));
    }

    #[tokio::test]
    async fn test_get_active_exceptions_domain_without_lock_dates() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let company = recs.model("res.company").browse(vec![Id::Db(2)]);
        for field in SOFT_LOCK_DATE_FIELDS {
            company.set(field, Value::Bool(false)).await.unwrap();
        }
        let ret = recs
            .call(
                "_get_active_exceptions_domain",
                &[company.id().unwrap().to_value(), Value::from_vec(SOFT_LOCK_DATE_FIELDS.iter().copied().map(Value::from).collect::<Vec<_>>())],
                &Object::new(),
            )
            .await
            .unwrap();
        // `Domain.OR(empty)` is FALSE and absorbs the AND parts
        assert_eq!(Value::from_vec(Domain::false_().iter_legacy()), into_value(ret));
    }

    #[tokio::test]
    async fn test_compute_lock_dates() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(7)]);
        recs.set("lock_date_field", v!("sale_lock_date")).await.unwrap();
        recs.set("lock_date", Value::from(NaiveDate::from_ymd_opt(2024, 6, 1).unwrap())).await.unwrap();
        recs.call("_compute_lock_dates", &[], &Object::new()).await.unwrap();
        // the changed field gets the exception's date, the others date.max
        assert_eq!(recs.get("sale_lock_date").await.unwrap(), recs.get("lock_date").await.unwrap());
        let max = Value::from(date_max());
        assert_eq!(recs.get("fiscalyear_lock_date").await.unwrap(), max);
        assert_eq!(recs.get("tax_lock_date").await.unwrap(), max);
        assert_eq!(recs.get("purchase_lock_date").await.unwrap(), max);
    }

    #[tokio::test]
    async fn test_compute_state() {
        let (env, class) = null_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        let now = env.cr().now().await.unwrap();
        // active, no end datetime
        recs.set("active", true).await.unwrap();
        recs.set("end_datetime", Value::Null).await.unwrap();
        recs.call("_compute_state", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("state").await.unwrap(), v!("active"));
        // expired: the end datetime has passed
        recs.set("end_datetime", now - chrono::Duration::seconds(60)).await.unwrap();
        recs.call("_compute_state", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("state").await.unwrap(), v!("expired"));
        // still active: the end datetime is in the future
        recs.set("end_datetime", now + chrono::Duration::seconds(60)).await.unwrap();
        recs.call("_compute_state", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("state").await.unwrap(), v!("active"));
        // revoked: not active anymore
        recs.set("active", false).await.unwrap();
        recs.call("_compute_state", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("state").await.unwrap(), v!("revoked"));
    }

    #[tokio::test]
    async fn test_compute_display_name() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(42)]);
        recs.call("_compute_display_name", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("display_name").await.unwrap(), v!("Lock Date Exception 42"));
    }

    #[tokio::test]
    async fn test_copy_refuses_duplication() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let err = recs.call("copy", &[Value::Null], &Object::new()).await.unwrap_err();
        assert!(
            err.to_string().contains("You cannot duplicate a Lock Date Exception."),
            "{err}"
        );
    }

    #[tokio::test]
    async fn test_recreate_empty_returns_an_empty_recordset() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let ret = recs.call("_recreate", &[], &Object::new()).await.unwrap();
        let Ret::Records(new_records) = ret else {
            panic!("_recreate() should return a recordset");
        };
        assert!(new_records.is_empty());
        assert_eq!(new_records.model_name(), "account.lock_exception");
    }

    #[tokio::test]
    async fn test_create_vals_preprocessing_moves_the_lock_date_field() {
        let (env, class) = null_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), ());
        let company = recs.model("res.company").browse(vec![Id::Db(1)]);
        company
            .set("tax_lock_date", Value::from(NaiveDate::from_ymd_opt(2024, 5, 1).unwrap()))
            .await
            .unwrap();
        // the company default comes from the context (`allowed_company_ids`)
        let recs = recs.with_context(vals! {"allowed_company_ids": v!([1])});

        // `{'tax_lock_date': ...}` is moved into `lock_date_field`/`lock_date`
        // and `company_lock_date` is fetched from the company
        let mut vals_list = vec![vals! {
            "tax_lock_date": Value::from(NaiveDate::from_ymd_opt(2024, 7, 1).unwrap()),
        }];
        prepare_create_vals(&recs, &mut vals_list).await.unwrap();
        let vals = &vals_list[0];
        assert_eq!(vals.get("lock_date_field"), Some(&v!("tax_lock_date")));
        assert_eq!(vals.get("lock_date").and_then(Value::as_date), NaiveDate::from_ymd_opt(2024, 7, 1));
        assert!(!vals.contains_key("tax_lock_date")); // `vals.pop(field)`
        assert_eq!(
            vals.get("company_lock_date").and_then(Value::as_date),
            NaiveDate::from_ymd_opt(2024, 5, 1)
        );

        // explicit `company_lock_date` and `company_id` are kept
        let mut vals_list = vec![vals! {
            "lock_date_field": "sale_lock_date",
            "lock_date": "2025-01-01",
            "company_lock_date": "2024-02-02",
            "company_id": v!(1),
        }];
        prepare_create_vals(&recs, &mut vals_list).await.unwrap();
        let vals = &vals_list[0];
        assert_eq!(vals.get("lock_date_field"), Some(&v!("sale_lock_date")));
        assert_eq!(
            vals.get("company_lock_date").and_then(Value::as_date),
            NaiveDate::from_ymd_opt(2024, 2, 2)
        );

        // two changed fields at once is refused
        let mut vals_list = vec![vals! {
            "fiscalyear_lock_date": "2025-01-01",
            "tax_lock_date": "2025-01-01",
        }];
        let err = prepare_create_vals(&recs, &mut vals_list).await.unwrap_err();
        assert!(err.to_string().contains("exactly one lock date field"), "{err}");
    }

    #[tokio::test]
    async fn test_get_audit_trail_during_exception_domain() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(9)]);
        recs.set("company_id", v!(1)).await.unwrap();
        recs.set("user_id", v!(2)).await.unwrap();
        let create_date =
            chrono::NaiveDateTime::parse_from_str("2024-03-01 10:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        recs.set("create_date", create_date).await.unwrap();
        let lock_date = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        recs.set("lock_date", Value::from(lock_date)).await.unwrap();
        let company_lock_date = NaiveDate::from_ymd_opt(2024, 6, 30).unwrap();
        recs.set("company_lock_date", Value::from(company_lock_date)).await.unwrap();
        // `self.user_id.partner_id.id`
        let user = recs.model("res.users").browse(vec![Id::Db(2)]);
        user.set("partner_id", v!(3)).await.unwrap();

        let ret = recs
            .call("_get_audit_trail_during_exception_domain", &[], &Object::new())
            .await
            .unwrap();
        assert_eq!(
            into_value(ret),
            v!([
                v!(["account_audit_log_move_id.company_id", "child_of", v!(1)]),
                v!(["create_date", ">=", Value::from(create_date)]),
                v!(["author_id", "=", v!(3)]),
                v!(["account_audit_log_move_id.date", ">=", Value::from(lock_date)]),
                v!(["account_audit_log_move_id.date", "<=", Value::from(company_lock_date)]),
            ])
        );
    }

    /// Without `user_id` the domain has no `author_id` condition, and the
    /// date restrictions are added only for the set dates.
    #[tokio::test]
    async fn test_get_audit_trail_domain_without_user_and_dates() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(9)]);
        recs.set("company_id", v!(1)).await.unwrap();
        recs.set("user_id", Value::Bool(false)).await.unwrap();
        let create_date =
            chrono::NaiveDateTime::parse_from_str("2024-03-01 10:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        recs.set("create_date", create_date).await.unwrap();
        recs.set("lock_date", Value::Bool(false)).await.unwrap();
        recs.set("company_lock_date", Value::Bool(false)).await.unwrap();

        let ret = recs
            .call("_get_audit_trail_during_exception_domain", &[], &Object::new())
            .await
            .unwrap();
        assert_eq!(
            into_value(ret),
            v!([
                v!(["account_audit_log_move_id.company_id", "child_of", v!(1)]),
                v!(["create_date", ">=", Value::from(create_date)]),
            ])
        );
    }

    #[tokio::test]
    async fn test_defaults_from_the_environment() {
        let (env, class) = null_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        // `default=lambda self: self.env.user`
        let user_id = into_value(recs.call("_default_user_id", &[], &Object::new()).await.unwrap());
        assert_eq!(user_id, v!(odoo::init::SUPERUSER_ID));
        // `default=lambda self: self.env.company`: the context company
        let recs = recs.with_context(vals! {"allowed_company_ids": v!([5])});
        let company_id = into_value(recs.call("_default_company_id", &[], &Object::new()).await.unwrap());
        assert_eq!(company_id, v!(5));
    }

    #[test]
    fn test_ids_of_value_shapes() {
        assert_eq!(ids_of_value(&v!(42)), vec![Id::Db(42)]);
        assert_eq!(ids_of_value(&v!([1, 2])), vec![Id::Db(1), Id::Db(2)]);
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        assert!(ids_of_value(&Value::Null).is_empty());
    }
}
