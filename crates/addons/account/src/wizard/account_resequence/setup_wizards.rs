//! Port of `odoo/addons/account/wizard/setup_wizards.py` (unit
//! account-wiz-account_resequence): `AccountFinancialYearOp`
//! (`account.financial.year.op`), the fiscal-year opening wizard, and
//! `AccountSetupBankManualConfig` (`account.setup.bank.manual.config`), the
//! manual bank-journal setup wizard.

use std::sync::Arc;

use chrono::NaiveDate;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{call_recs, ids_of_value, m2o_id_value, rec_ids_value, ret_value};

// ---------------------------------------------------------------------------
// `AccountFinancialYearOp` (setup_wizards.py:10-97).
// ---------------------------------------------------------------------------

/// The `MONTH_SELECTION` of `res.company` (account/models/company.py:20-33),
/// the selection `fiscalyear_last_month` is related to.
const MONTH_SELECTION: &[(&str, &str)] = &[
    ("1", "January"),
    ("2", "February"),
    ("3", "March"),
    ("4", "April"),
    ("5", "May"),
    ("6", "June"),
    ("7", "July"),
    ("8", "August"),
    ("9", "September"),
    ("10", "October"),
    ("11", "November"),
    ("12", "December"),
];

/// `class AccountFinancialYearOp(models.TransientModel)` (setup_wizards.py:10):
/// "Opening Balance of Financial Year"
pub struct AccountFinancialYearOp;

impl ModelDef for AccountFinancialYearOp {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.financial.year.op") // _name
            .description("Opening Balance of Financial Year") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("company_id", "res.company").required(true),
            FieldDef::boolean("opening_move_posted")
                .string("Opening Move Posted")
                .compute("_compute_opening_move_posted"),
            FieldDef::date("opening_date")
                .string("Opening Date")
                .required(true)
                .related("company_id.account_opening_date")
                .help("Date from which the accounting is managed in Odoo. It is the date of the opening entry.")
                .readonly(false),
            FieldDef::integer("fiscalyear_last_day")
                .related("company_id.fiscalyear_last_day")
                .required(true)
                .readonly(false)
                .help("The last day of the month will be used if the chosen day doesn't exist."),
            FieldDef::selection(
                "fiscalyear_last_month",
                SelectionSpec::Static(MONTH_SELECTION.iter().map(|(k, l)| (k.to_string(), l.to_string())).collect()),
            )
            .related("company_id.fiscalyear_last_month")
            .readonly(false)
            .required(true)
            .help("The last day of the month will be used if the chosen day doesn't exist."),
            FieldDef::boolean("company_vat_disabled").related("company_id.vat_disabled").readonly(false),
            FieldDef::boolean("company_vat_disabled_available").related("company_id.vat_disabled_available"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_opening_move_posted", _compute_opening_move_posted)
                .depends(&["company_id.account_opening_move_id"]),
            Method::new("_check_fiscalyear", _check_fiscalyear).constrains(&["fiscalyear_last_day", "fiscalyear_last_month"]),
            Method::new("_company_fields_to_update", _company_fields_to_update).model(),
            Method::new("_update_company", _update_company).model(),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("action_save_onboarding_fiscal_year", action_save_onboarding_fiscal_year),
        ]
    }
}

method! {
    /// `_compute_opening_move_posted(self)` (setup_wizards.py:26),
    /// `@api.depends('company_id.account_opening_move_id')`.
    pub async fn _compute_opening_move_posted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // `record.company_id.opening_move_posted()` — the account company
            // models unit owns it
            let company = record.recs("company_id").await?;
            let posted = ret_value(
                company.call("opening_move_posted", &[], &Object::new()).await?,
                "res.company.opening_move_posted",
            )?;
            record.set("opening_move_posted", Value::Bool(posted.is_truthy())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_fiscalyear(self)` (setup_wizards.py:31),
    /// `@api.constrains('fiscalyear_last_day', 'fiscalyear_last_month')` —
    /// we try if the date exists in 2020, which is a leap year.
    /// We do not define the constrain on res.company, since the recomputation
    /// of the related fields is done one field at a time.
    pub async fn _check_fiscalyear(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wiz in recs.iter() {
            // `date(2020, int(wiz.fiscalyear_last_month), wiz.fiscalyear_last_day)`
            let month = wiz
                .get("fiscalyear_last_month")
                .await?
                .to_string()
                .parse::<u32>()
                .ok();
            let day = wiz.get("fiscalyear_last_day").await?.to_i64().unwrap_or(0);
            let valid = month
                .filter(|month| (1..=12).contains(month))
                .and_then(|month| NaiveDate::from_ymd_opt(2020, month, day.max(0) as u32))
                .is_some();
            if !valid {
                // `except ValueError: raise ValidationError(_('Incorrect fiscal year date: ...'))`
                return Err(OdooError::validation(format!(
                    "Incorrect fiscal year date: day is out of range for month. Month: {}; Day: {}",
                    wiz.get("fiscalyear_last_month").await?.to_string(),
                    day,
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_company_fields_to_update(self)` (setup_wizards.py:45), `@api.model`:
    /// the wizard fields mirrored on the company (a Python set; the port
    /// carries it as a list).
    pub async fn _company_fields_to_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!([
            "fiscalyear_last_day",
            "fiscalyear_last_month",
            "opening_date",
            "company_vat_disabled",
        ])))
    }
}

/// The `company_fields_to_update` mapping of `_update_company` (setup_wizards.py:54):
/// the wizard field name to the company field name (`{k: k for k in
/// _company_fields_to_update()}` with the two renamed entries).
fn company_fields_to_update_map() -> Vec<(&'static str, &'static str)> {
    vec![
        ("fiscalyear_last_day", "fiscalyear_last_day"),
        ("fiscalyear_last_month", "fiscalyear_last_month"),
        ("opening_date", "account_opening_date"),
        ("company_vat_disabled", "vat_disabled"),
    ]
}

method! {
    /// `_update_company(self, company_id, vals)` (setup_wizards.py:49),
    /// `@api.model`: push the wizard values onto the company, then move the
    /// opening move when the opening date changed.
    ///
    /// Amazing workaround: non-stored related fields on company are a BAD idea since the 3 fields
    /// must follow the constraint '_check_fiscalyear_last_day'. The thing is, in case of related
    /// fields, the inverse write is done one value at a time, and thus the constraint is verified
    /// one value at a time... so it is likely to fail.
    pub async fn _update_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: Value = p.get("company_id", Value::Bool(false))?;
        let vals: Object = p.get("vals", Value::object())?.as_object().cloned().unwrap_or_default();
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_id));
        // `if company_id in self.env.companies and self.env.user.has_group('account.group_account_manager'):`
        let mut company_to_update = company.clone();
        let allowed = recs.env().companies().await?;
        let in_companies = allowed.ids().iter().any(|id| company.ids().first() == Some(id));
        if in_companies {
            let has_group = ret_value(
                recs.env()
                    .user()
                    .call("has_group", &[v!("account.group_account_manager")], &Object::new())
                    .await?,
                "res.users.has_group",
            )?
            .is_truthy();
            if has_group {
                company_to_update = company.sudo(true);
            }
        }
        // `company_to_update.write({company_field: vals[wizard_field] for wizard_field,
        //     company_field in company_fields_to_update.items() if wizard_field in vals})`
        let mut company_vals = Object::new();
        for (wizard_field, company_field) in company_fields_to_update_map() {
            if let Some(value) = vals.get(wizard_field) {
                company_vals.insert(company_field.to_string(), value.clone());
            }
        }
        if !company_vals.is_empty() {
            company_to_update.write(company_vals).await?;
        }
        // `opening_date = vals.get('opening_date', company_id.account_opening_date)`
        let opening_date = match vals.get("opening_date") {
            Some(value) => value.clone(),
            None => company.get("account_opening_date").await?,
        };
        let opening_move = company.recs("account_opening_move_id").await?;
        if opening_date.is_truthy() && opening_move.get("state").await?.as_str() == Some("draft") {
            let date = opening_date
                .as_date()
                .ok_or_else(|| OdooError::internal("fields.Date.from_string: opening_date is not a date"))?;
            opening_move
                .write(vals! {"date": Value::from(date - chrono::Duration::days(1))})
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (setup_wizards.py:71), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Bool(false))?;
        p.done()?;
        let mut vals_list: Vec<Object> = vals_list
            .as_slice()
            .unwrap_or(&[])
            .iter()
            .map(|vals| vals.as_object().cloned().unwrap_or_default())
            .collect();
        for vals in &mut vals_list {
            if let Some(company_id) = vals.get("company_id").cloned() {
                // `company = self.env['res.company'].browse(vals['company_id'])`
                let company = recs.model("res.company").browse(ids_of_value(&company_id));
                ret_value(
                    recs.call("_update_company", &[super::rec_ids_value(&company)?, Value::Object(vals.clone())], &Object::new()).await?,
                    "_update_company",
                )?;

                for key in company_fields_to_update_map().into_iter().map(|(wizard_field, _)| wizard_field) {
                    vals.shift_remove(key);
                }
            }
        }

        // `super().create(vals_list)` with the cleaned vals
        cx.call_super(recs, &[Value::from_vec(vals_list)], kwargs).await
    }
}

method! {
    /// `write(self, vals)` (setup_wizards.py:82).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Value::object())?.as_object().cloned().unwrap_or_default();
        p.done()?;
        for wiz in recs.iter() {
            let company = wiz.recs("company_id").await?;
            ret_value(
                wiz.call("_update_company", &[rec_ids_value(&company)?, Value::Object(vals.clone())], &Object::new()).await?,
                "_update_company",
            )?;
        }

        let mut vals = vals;
        for key in company_fields_to_update_map().into_iter().map(|(wizard_field, _)| wizard_field) {
            vals.shift_remove(key);
        }

        cx.call_super(recs, &[Value::Object(vals)], kwargs).await
    }
}

method! {
    /// `action_save_onboarding_fiscal_year(self)` (setup_wizards.py:91).
    pub async fn action_save_onboarding_fiscal_year(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `self.env['onboarding.onboarding.step'].sudo().with_company(self.company_id)
        //     .action_validate_step('account.onboarding_onboarding_step_fiscal_year')`
        let company = recs.recs("company_id").await?;
        let step_model = recs.model("onboarding.onboarding.step").sudo(true).with_company(&company).await?;
        let step_state = ret_value(
            step_model
                .call("action_validate_step", &[v!("account.onboarding_onboarding_step_fiscal_year")], &Object::new())
                .await?,
            "onboarding.onboarding.step.action_validate_step",
        )?;
        // move the state to DONE to avoid an update in the web_read
        if step_state.as_str() == Some("JUST_DONE") {
            let dashboard = recs
                .env()
                .ref_("account.onboarding_onboarding_account_dashboard", true)
                .await?
                .ok_or_else(|| OdooError::internal("ref(): 'account.onboarding_onboarding_account_dashboard' not found"))?;
            dashboard.sudo(true).call("_prepare_rendering_values", &[], &Object::new()).await?;
        }
        Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "soft_reload"})))
    }
}

// ---------------------------------------------------------------------------
// `AccountSetupBankManualConfig` (setup_wizards.py:100-201).
// ---------------------------------------------------------------------------

/// `class AccountSetupBankManualConfig(models.TransientModel)` (setup_wizards.py:100):
/// "Bank setup manual config"
pub struct AccountSetupBankManualConfig;

impl ModelDef for AccountSetupBankManualConfig {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.setup.bank.manual.config") // _name
            .inherits(&[("res.partner.bank", "res_partner_bank_id")]) // _inherits
            .description("Bank setup manual config") // _description
            .check_company_auto(true) // _check_company_auto
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("res_partner_bank_id", "res.partner.bank")
                .ondelete("cascade")
                .delegate()
                .required(true),
            // `default=lambda self: self.linked_journal_id.name` — registered
            // as the `_default_new_journal_name` method
            FieldDef::char("new_journal_name")
                .default("_default_new_journal_name")
                .inverse("set_linked_journal_id")
                .required(true)
                .help("Will be used to name the Journal related to this bank account"),
            FieldDef::many2one("linked_journal_id", "account.journal")
                .string("Journal")
                .inverse("set_linked_journal_id")
                .compute("_compute_linked_journal_id")
                .check_company(true),
            // `default=lambda self: self._number_unlinked_journal('bank')`
            FieldDef::integer("num_journals_without_account_bank").default("_default_num_journals_without_account_bank"),
            FieldDef::integer("num_journals_without_account_credit").default("_default_num_journals_without_account_credit"),
            FieldDef::many2one("company_id", "res.company").required(true).compute("_compute_company_id"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_number_unlinked_journal", _number_unlinked_journal),
            Method::new("_onchange_account_number", _onchange_account_number).onchange(&["account_number"]),
            Method::new("create", create_bank_manual_config).create_multi(),
            Method::new("_onchange_new_journal_related_data", _onchange_new_journal_related_data)
                .onchange(&["linked_journal_id"]),
            // Despite its name, journal_id is actually a One2many field
            Method::new("_compute_linked_journal_id", _compute_linked_journal_id).depends(&["journal_id"]),
            Method::new("default_linked_journal_id", default_linked_journal_id),
            Method::new("set_linked_journal_id", set_linked_journal_id),
            Method::new("validate", validate),
            Method::new("_compute_company_id", _compute_company_id),
            Method::new("_default_new_journal_name", _default_new_journal_name).model(),
            Method::new("_default_num_journals_without_account_bank", _default_num_journals_without_account_bank).model(),
            Method::new("_default_num_journals_without_account_credit", _default_num_journals_without_account_credit).model(),
        ]
    }
}

/// The `journal_type` of the context (`'bank'` by default).
fn journal_type_of(recs: &Records) -> String {
    recs.env()
        .context()
        .get("journal_type")
        .and_then(Value::as_str)
        .unwrap_or("bank")
        .to_string()
}

method! {
    /// `_default_new_journal_name` — the `default=lambda self:
    /// self.linked_journal_id.name` of `new_journal_name`.
    pub async fn _default_new_journal_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let journal = recs.recs("linked_journal_id").await?;
        let name = if journal.len() == 1 {
            journal.get("name").await?
        } else {
            Value::Bool(false)
        };
        Ok(Ret::Value(name))
    }
}

method! {
    /// `_default_num_journals_without_account_bank` — the `default=lambda
    /// self: self._number_unlinked_journal('bank')`.
    pub async fn _default_num_journals_without_account_bank(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let count = ret_value(recs.call("_number_unlinked_journal", &[v!("bank")], &Object::new()).await?, "_number_unlinked_journal")?;
        Ok(Ret::Value(count))
    }
}

method! {
    /// `_default_num_journals_without_account_credit` — the `default=lambda
    /// self: self._number_unlinked_journal('credit')`.
    pub async fn _default_num_journals_without_account_credit(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let count = ret_value(
            recs.call("_number_unlinked_journal", &[v!("credit")], &Object::new()).await?,
            "_number_unlinked_journal",
        )?;
        Ok(Ret::Value(count))
    }
}

method! {
    /// `_number_unlinked_journal(self, journal_type)` (setup_wizards.py:117).
    pub async fn _number_unlinked_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let journal_type: String = p.get("journal_type", String::from("bank"))?;
        p.done()?;
        // `('id', '!=', self.default_linked_journal_id(journal_type))`
        let default_id = ret_value(
            recs.call("default_linked_journal_id", &[Value::from(journal_type.as_str())], &Object::new()).await?,
            "default_linked_journal_id",
        )?;
        let count = recs
            .model("account.journal")
            .search_count(
                &v!([
                    v!(["type", "=", journal_type]),
                    v!(["bank_account_id", "=", false]),
                    v!(["id", "!=", default_id]),
                ]),
                None,
            )
            .await?;
        Ok(Ret::Value(Value::Int(count)))
    }
}

method! {
    /// `_onchange_account_number(self)` (setup_wizards.py:125),
    /// `@api.onchange('account_number')` — `account_number` comes from the
    /// `res.partner.bank` delegate.
    pub async fn _onchange_account_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let account_number = record.get("account_number").await?;
            record.set("new_journal_name", account_number).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (setup_wizards.py:130), `@api.model_create_multi`:
    /// this wizard is only used to setup an account for the current active
    /// company, so we always inject the corresponding partner when creating
    /// the model.
    pub async fn create_bank_manual_config(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Bool(false))?;
        p.done()?;
        let mut vals_list: Vec<Object> = vals_list
            .as_slice()
            .unwrap_or(&[])
            .iter()
            .map(|vals| vals.as_object().cloned().unwrap_or_default())
            .collect();
        let company = recs.env().company().await?;
        let partner_id = company.recs("partner_id").await?;
        for vals in &mut vals_list {
            // `vals['partner_id'] = self.env.company.partner_id.id`
            vals.insert("partner_id".to_string(), m2o_id_value(&partner_id));
            // `vals['new_journal_name'] = vals['account_number']` — a
            // KeyError when the account number is missing
            let account_number = vals
                .get("account_number")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'account_number'"))?;
            vals.insert("new_journal_name".to_string(), account_number);
        }

        let cleaned = Value::from_vec(vals_list);
        cx.call_super(recs, &[cleaned], kwargs).await
    }
}

method! {
    /// `_onchange_new_journal_related_data(self)` (setup_wizards.py:142),
    /// `@api.onchange('linked_journal_id')`.
    pub async fn _onchange_new_journal_related_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let linked_journal = record.recs("linked_journal_id").await?;
            if !linked_journal.is_empty() {
                let name = linked_journal.get("name").await?;
                record.set("new_journal_name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_linked_journal_id(self)` (setup_wizards.py:148),
    /// `@api.depends('journal_id')` — despite its name, journal_id is actually
    /// a One2many field.
    pub async fn _compute_linked_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let journal_type = journal_type_of(recs);
        for record in recs.iter() {
            // `record.journal_id and record.journal_id[0] or record.default_linked_journal_id(journal_type)`
            let journals = record.recs("journal_id").await?;
            let linked = if !journals.is_empty() {
                m2o_id_value(&journals.at(0)?)
            } else {
                ret_value(
                    record.call("default_linked_journal_id", &[Value::from(journal_type.as_str())], &Object::new()).await?,
                    "default_linked_journal_id",
                )?
            };
            record.set("linked_journal_id", linked).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `default_linked_journal_id(self, journal_type)` (setup_wizards.py:153):
    /// the first journal of the type without a bank account and without moves.
    pub async fn default_linked_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let journal_type: String = p.get("journal_type", String::from("bank"))?;
        p.done()?;
        // `self.env['account.move'].search_fetch([...], ['journal_id']).journal_id`
        let journals_with_moves = recs
            .model("account.move")
            .search_fetch(
                &v!([
                    v!(["journal_id", "!=", false]),
                    v!(["journal_id.type", "=", journal_type.clone()]),
                ]),
                Some(&["journal_id"]),
                0,
                None,
                None,
            )
            .await?
            .mapped_recs("journal_id")
            .await?;
        // `self.env['account.journal'].search([...], limit=1).id`
        let journal = recs
            .model("account.journal")
            .search(
                &v!([
                    v!(["type", "=", journal_type]),
                    v!(["bank_account_id", "=", false]),
                    v!(["id", "not in", super::ids_list_value_of(&journals_with_moves)]),
                ]),
                0,
                Some(1),
                None,
            )
            .await?;
        Ok(Ret::Value(m2o_id_value(&journal)))
    }
}

method! {
    /// `set_linked_journal_id(self)` (setup_wizards.py:171): called when
    /// saving the wizard; the inverse of `new_journal_name` and
    /// `linked_journal_id`.
    pub async fn set_linked_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let journal_type = journal_type_of(recs);
        for record in recs.iter() {
            let selected_journal = record.recs("linked_journal_id").await?;
            if selected_journal.is_empty() {
                // `self.env['account.journal']._get_next_journal_default_code(journal_type, self.env.company)`
                let company = recs.env().company().await?;
                let new_journal_code = ret_value(
                    recs.model("account.journal")
                        .call(
                            "_get_next_journal_default_code",
                            &[Value::from(journal_type.as_str()), rec_ids_value(&company)?],
                            &Object::new(),
                        )
                        .await?,
                    "account.journal._get_next_journal_default_code",
                )?
                .to_string();
                let bank_account = record.recs("res_partner_bank_id").await?;
                let create_vals = v!({
                    "name": record.get("new_journal_name").await?,
                    "code": new_journal_code,
                    "type": journal_type.clone(),
                    "company_id": rec_ids_value(&company)?,
                    "bank_account_id": m2o_id_value(&bank_account),
                    "bank_statements_source": "undefined",
                });
                record
                    .set(
                        "linked_journal_id",
                        m2o_id_value(&call_recs(
                            recs.model("account.journal")
                                .call("create", &[v!([create_vals])], &Object::new())
                                .await?,
                            &recs.model("account.journal"),
                        )),
                    )
                    .await?;
            } else {
                // `selected_journal.bank_account_id = record.res_partner_bank_id.id
                //  selected_journal.name = record.new_journal_name`
                let bank_account = record.recs("res_partner_bank_id").await?;
                selected_journal.set("bank_account_id", m2o_id_value(&bank_account)).await?;
                let name = record.get("new_journal_name").await?;
                selected_journal.set("name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `validate(self)` (setup_wizards.py:192): called by the validation
    /// button of this wizard. Serves as an extension hook in
    /// account_bank_statement_import.
    pub async fn validate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "soft_reload"})))
    }
}

method! {
    /// `_compute_company_id(self)` (setup_wizards.py:198).
    pub async fn _compute_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            if !wizard.get("company_id").await?.is_truthy() {
                let company = recs.env().company().await?;
                wizard.set("company_id", m2o_id_value(&company)).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The classes of this unit file, for `defs()` — in the order of the Python
/// file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountFinancialYearOp), Arc::new(AccountSetupBankManualConfig)]
}
