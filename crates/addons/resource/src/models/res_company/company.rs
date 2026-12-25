//! Port of `odoo/addons/resource/models/res_company.py` (unit
//! resource-mdl-res_company): the `res.company` extension of the `resource`
//! addon — the working-hours fields, the timezone of the company and the
//! default calendar creation.

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
// `use odoo_orm::method;` also brings the `method!` macro into scope (it is
// `#[macro_export]`ed at the crate root).
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

use odoo_orm::fields_temporal::date_context_today;

use super::timezones;

/// `res.company` (`_inherit = 'res.company'`, res_company.py:8): the working
/// hours of the company, its timezone and the creation of the default
/// calendar.
pub struct ResCompany;

impl ModelDef for ResCompany {
    fn module(&self) -> &'static str {
        "resource"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.company'`, no `_name`: a pure extension.
        ModelMeta::extending(&["res.company"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // res_company.py:11
            FieldDef::one2many("resource_calendar_ids", "resource.calendar", "company_id").string("Working Hours"),
            // res_company.py:13
            FieldDef::many2one("resource_calendar_id", "resource.calendar")
                .string("Default Working Hours")
                .ondelete("restrict"),
            // res_company.py:15 — `fields.Selection(_tz_get, ...)`: the
            // selection list of the `base` port's `_TZS` (see `timezones::_TZS`).
            FieldDef::selection("tz", SelectionSpec::Static(timezones::_tz_get()))
                .string("Timezone")
                .compute("_compute_tz")
                .store(true)
                .readonly(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('country_id')
            Method::new("_compute_tz", company_compute_tz).depends(&["country_id"]),
            // @api.model
            Method::new("_init_data_resource_calendar", company_init_data_resource_calendar).model(),
            Method::new("_create_resource_calendar", company_create_resource_calendar),
            Method::new("_prepare_resource_calendar_values", company_prepare_resource_calendar_values),
            // @api.model_create_multi
            Method::new("create", company_create).create_multi(),
            Method::new("_get_company_tz", company_get_company_tz),
            Method::new("_get_company_today", company_get_company_today),
        ]
    }
}

method! {
    /// `_compute_tz(self)` (res_company.py:20): the timezone of the company —
    /// the context / user timezone, refined to the only timezone of the
    /// country when it has exactly one.
    async fn company_compute_tz(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `country_tz = _country_timezones()`
        let country_tz = timezones::country_timezones();
        for company in recs.iter() {
            // Python: `self.env.context.get('tz') or self.env.user.tz or 'UTC'`
            let context_tz = company.env().context().get("tz").and_then(Value::as_str);
            let user_tz = company.env().user().get("tz").await?;
            let user_tz = user_tz.as_str().filter(|tz| !tz.is_empty());
            let mut tz = context_tz.or(user_tz).unwrap_or("UTC").to_string();
            // Python: `if company.country_id:`
            if company.get("country_id").await?.is_truthy() {
                let code = company.recs("country_id").await?.get("code").await?;
                if let Some(code) = code.as_str() {
                    if let Some(country_timezones) = country_tz.get(code) {
                        if country_timezones.len() == 1 {
                            tz = country_timezones[0].clone();
                        }
                    }
                }
            }
            company.set("tz", tz).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_init_data_resource_calendar(self)` (res_company.py:30): create the
    /// default calendar of every company that has none.
    async fn company_init_data_resource_calendar(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.search([('resource_calendar_id', '=', False)])._create_resource_calendar()`
        let companies = recs
            .search(&v!([v!(["resource_calendar_id", "=", false])]), 0, None, None)
            .await?;
        companies.call("_create_resource_calendar", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_create_resource_calendar(self)` (res_company.py:33): create a default
    /// working schedule for each company of ``self`` and set it as their
    /// ``resource_calendar_id``.
    async fn company_create_resource_calendar(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `vals_list = [company._prepare_resource_calendar_values() for company in self]`
        let mut vals_list: Vec<Object> = Vec::new();
        for company in recs.iter() {
            let ret = company.call("_prepare_resource_calendar_values", &[], &Object::new()).await?;
            let vals = match ret {
                Ret::Value(value) => value.as_object().cloned().ok_or_else(|| {
                    OdooError::internal("_prepare_resource_calendar_values() did not return a dict")
                })?,
                _ => return Err(OdooError::internal("_prepare_resource_calendar_values() did not return a value")),
            };
            vals_list.push(vals);
        }
        // Python: `resource_calendars = self.env['resource.calendar'].create(vals_list)`
        let resource_calendars = recs.model("resource.calendar").create(vals_list).await?;
        // Python: `for company, calendar in zip(self, resource_calendars): company.resource_calendar_id = calendar`
        for (company, calendar) in recs.iter().zip(resource_calendars.iter()) {
            company.set("resource_calendar_id", calendar.id()?.to_value()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_prepare_resource_calendar_values(self)` (res_company.py:44): hook
    /// returning the creation values of the company's default working schedule
    /// (40 hours/week by default).
    async fn company_prepare_resource_calendar_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python: `{'name': _('40 hours/week'), 'company_id': self.id}`
        Ok(Ret::Value(vals! {"name": "40 hours/week", "company_id": recs.id()?.to_value()}.into()))
    }
}

method! {
    /// `create(self, vals_list)` (res_company.py:54): create the companies,
    /// give each one without a calendar its default calendar, and fix the
    /// company of calendars created from the form view (no `company_id` set
    /// because the record was still not created).
    async fn company_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        // Python: `companies = super().create(vals_list)`
        let Ret::Records(companies) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("super().create() did not return a recordset"));
        };
        // Python: `companies.filtered(lambda c: not c.resource_calendar_id)`
        let companies_without_calendar = companies
            .filtered(|company| {
                Box::pin(async move { Ok(!company.get("resource_calendar_id").await?.is_truthy()) })
            })
            .await?;
        if !companies_without_calendar.is_empty() {
            // Python: `companies_without_calendar.sudo()._create_resource_calendar()`
            companies_without_calendar
                .sudo(true)
                .call("_create_resource_calendar", &[], &Object::new())
                .await?;
        }
        for company in companies.iter() {
            let calendar = company.recs("resource_calendar_id").await?;
            // Python: `if not company.resource_calendar_id.company_id:` — the
            // assignment is a no-op on an empty recordset, like Python
            if !calendar.get("company_id").await?.is_truthy() {
                calendar.set("company_id", company.id()?.to_value()).await?;
            }
        }
        Ok(companies.into())
    }
}

method! {
    /// `_get_company_tz(self)` (res_company.py:65): timezone of the company,
    /// else of the user, else UTC.
    async fn company_get_company_tz(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let tz = recs.get("tz").await?;
        if tz.is_truthy() {
            return Ok(Ret::Value(tz));
        }
        let user_tz = recs.env().user().get("tz").await?;
        if user_tz.is_truthy() {
            return Ok(Ret::Value(user_tz));
        }
        Ok(Ret::Value(v!("UTC")))
    }
}

method! {
    /// `_get_company_today(self)` (res_company.py:70): today's date in the
    /// timezone of the company.
    async fn company_get_company_today(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `fields.Date.context_today(self.with_context(tz=self._get_company_tz()))`
        let tz = match recs.call("_get_company_tz", &[], &Object::new()).await? {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_get_company_tz() did not return a value")),
        };
        let recs = recs.with_context(vals! {"tz": tz});
        let today = date_context_today(&recs, None).await?;
        Ok(Ret::Value(Value::from(today)))
    }
}
