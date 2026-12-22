//! Port of `odoo/addons/account/models/company.py`: the chart-of-accounts and
//! opening-move helpers of `ResCompany` — the account-code reflection,
//! `install_l10n_modules`, the existing-accounting probe, the chart-template
//! selection, the default opening move values, the unaffected-earnings account
//! and `_update_opening_move` (lines 656-669, 963-1021 and 1121-1155)
//! (unit account-mdl-company_2).

use std::collections::HashMap;

use odoo::prelude::*;

use odoo_orm::commands;
use odoo_orm::fields_temporal;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::util::{call_object, db_id, id_or_false, into_value, rec_ids_value, ret_records, ret_value};

// ---------------------------------------------------------------------------
// The account-code reflection (company.py:656-669).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `get_new_account_code(self, current_code, old_prefix, new_prefix)`
    /// (company.py:656): recompute a code after a prefix change.
    pub async fn get_new_account_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let current_code: String = p.get("current_code", String::new())?;
        let old_prefix: String = p.get("old_prefix", String::new())?;
        let new_prefix: String = p.get("new_prefix", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(get_new_account_code_impl(&current_code, &old_prefix, &new_prefix))))
    }
}

/// The body of [`get_new_account_code`] (company.py:656-658):
/// `new_prefix + current_code.replace(old_prefix, '', 1).lstrip('0').rjust(digits-len(new_prefix), '0')`.
pub(crate) fn get_new_account_code_impl(current_code: &str, old_prefix: &str, new_prefix: &str) -> String {
    let digits = current_code.chars().count();
    // `str.replace(old_prefix, '', 1)` — remove the first occurrence
    let without_prefix = match current_code.find(old_prefix) {
        Some(index) if !old_prefix.is_empty() => {
            let mut code = String::with_capacity(current_code.len());
            code.push_str(&current_code[..index]);
            code.push_str(&current_code[index + old_prefix.len()..]);
            code
        }
        _ => current_code.to_string(),
    };
    let stripped = without_prefix.trim_start_matches('0');
    // `rjust(digits - len(new_prefix), '0')` — pad on the left; Python returns
    // the string unchanged when it is already at least `width` wide (a
    // negative width included)
    let width = digits.saturating_sub(new_prefix.chars().count());
    let stripped_len = stripped.chars().count();
    if stripped_len >= width {
        format!("{new_prefix}{stripped}")
    } else {
        let padding = "0".repeat(width - stripped_len);
        format!("{new_prefix}{padding}{stripped}")
    }
}

odoo_orm::method! {
    /// `reflect_code_prefix_change(self, old_code, new_code)` (company.py:660).
    pub async fn reflect_code_prefix_change(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let old_code: String = p.get("old_code", String::new())?;
        let new_code: String = p.get("new_code", String::new())?;
        p.done()?;
        if old_code.is_empty() || new_code == old_code {
            return Ok(Ret::None);
        }
        let account_model = recs.model("account.account").with_company(recs).await?;
        let check_domain = ret_value(
            account_model
                .call("_check_company_domain", &[rec_ids_value(recs)?], &Object::new())
                .await?,
            "_check_company_domain",
        )?;
        let mut domain: Vec<Value> = check_domain.as_slice().unwrap_or(&[]).to_vec();
        domain.push(v!(["code", "=like", format!("{old_code}%")]));
        domain.push(v!(["account_type", "in", v!(["asset_cash", "liability_credit_card"])]));
        let accounts = account_model.search(&Value::from_vec(domain), 0, None, Some("code asc")).await?;
        for account in accounts.iter() {
            let account_code = account.get("code").await?.to_string();
            let code = Value::from(get_new_account_code_impl(&account_code, &old_code, &new_code));
            account.write(vals! {"code": code}).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The chart of accounts (company.py:1121-1155).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `get_chart_of_accounts_or_fail(self)` (company.py:1121).
    pub async fn get_chart_of_accounts_or_fail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account_model = recs.model("account.account");
        let check_domain = ret_value(
            account_model
                .call("_check_company_domain", &[rec_ids_value(recs)?], &Object::new())
                .await?,
            "_check_company_domain",
        )?;
        let account = account_model.search(&check_domain, 0, Some(1), None).await?;
        if account.is_empty() {
            let action = recs.env().ref_("account.action_account_config", true).await?;
            let action_id = match action {
                Some(action) if !action.is_empty() => action.id()?.to_value(),
                _ => Value::Bool(false),
            };
            let msg = "We cannot find a chart of accounts for this company, you should configure it. \n\
                       Please go to Account Configuration and select or install a fiscal localization.";
            return Err(OdooError::RedirectWarning {
                message: msg.to_string(),
                action: action_id,
                button_text: "Go to the configuration panel".to_string(),
                additional_context: Value::Null,
            });
        }
        Ok(Ret::Records(account))
    }
}

odoo_orm::method! {
    /// `install_l10n_modules(self)` (company.py:1131): schedule the chart
    /// template installation of the companies without one.
    pub async fn install_l10n_modules(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().context().get("chart_template_load").map(Value::is_truthy).unwrap_or(false) {
            // No automatic install during the loading of a chart_template
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let res = cx.call_super(recs, args, kwargs).await?;
        // Python: `if res := super().install_l10n_modules():`
        let res_value = into_value(res);
        if res_value.is_truthy() {
            let candidates = recs
                .filtered(|company| {
                    Box::pin(async move {
                        let country = company.recs("country_id").await?;
                        let chart_template = company.get("chart_template").await?;
                        Ok(!country.is_empty() && !chart_template.is_truthy())
                    })
                })
                .await?;
            for company in candidates.iter() {
                let parent = company.recs("parent_id").await?;
                let parent_template = if parent.is_empty() {
                    Value::Bool(false)
                } else {
                    parent.get("chart_template").await?
                };
                let template_code = if parent_template.is_truthy() {
                    parent_template
                } else {
                    let country = company.get("country_id").await?;
                    ret_value(
                        recs.model("account.chart.template")
                            .call("_guess_chart_template", &[country], &Object::new())
                            .await?,
                        "_guess_chart_template",
                    )?
                };
                if template_code == v!("generic_coa") {
                    continue;
                }
                let env = recs.env().clone();
                let company_id = company.id()?.to_value();
                let template_code_for_callback = template_code.clone();
                recs.env().cr().precommit.add(move || {
                    let env = env.clone();
                    let company_id = company_id.clone();
                    let template_code = template_code_for_callback.clone();
                    Box::pin(async move {
                        let company = env.model("res.company").browse(ids_of_id_value(&company_id));
                        // A chart template may have been loaded since, e.g. when the country was set by `_load`
                        if !company.get("chart_template").await?.is_truthy() {
                            env.model("account.chart.template")
                                .call("try_loading", &[template_code, rec_ids_value(&company)?], &Object::new())
                                .await?;
                        }
                        Ok(())
                    })
                });
            }
        }
        Ok(Ret::Value(res_value))
    }
}

/// A company id `Value` as the ids of `browse` (the record id the precommit
/// callback carries).
fn ids_of_id_value(value: &Value) -> Vec<Id> {
    value.to_ids().unwrap_or_default().into_iter().map(Id::Db).collect()
}

odoo_orm::method! {
    /// `_existing_accounting(self)` (company.py:1148): return True iff some
    /// accounting entries have already been made for the current company.
    pub async fn _existing_accounting(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let children = recs
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .search(&v!(["id", "child_of", recs.id()?.to_value()]), 0, None, None)
            .await?;
        let child_company_ids = children.int_ids()?;
        let count = recs
            .model("account.move.line")
            .sudo(true)
            .search_count(&v!(["company_id", "in", child_company_ids]), Some(1))
            .await?;
        Ok(Ret::Value(Value::Bool(count != 0)))
    }
}

odoo_orm::method! {
    /// `_chart_template_selection(self)` (company.py:1154): the selection of
    /// installable chart templates for the company country.
    pub async fn _chart_template_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let country = recs.get("country_id").await?;
        Ok(Ret::Value(ret_value(
            recs.model("account.chart.template")
                .call("_select_chart_template", &[country], &Object::new())
                .await?,
            "_select_chart_template",
        )?))
    }
}

// ---------------------------------------------------------------------------
// The opening move (company.py:963-1021 and 1023-1108).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_default_opening_move_values(self)` (company.py:963) — `@api.model`:
    /// get the default values to create the opening move.
    ///
    /// :return: A dictionary to be passed to account.move.create.
    pub async fn _get_default_opening_move_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let journal_model = recs.model("account.journal");
        let check_domain = ret_value(
            journal_model
                .call("_check_company_domain", &[rec_ids_value(recs)?], &Object::new())
                .await?,
            "_check_company_domain",
        )?;
        let mut domain: Vec<Value> = check_domain.as_slice().unwrap_or(&[]).to_vec();
        domain.push(v!(["type", "=", "general"]));
        let default_journal = journal_model.search(&Value::from_vec(domain), 0, Some(1), None).await?;

        if default_journal.is_empty() {
            return Err(OdooError::user(
                "Please install a chart of accounts or create a miscellaneous journal before proceeding.",
            ));
        }

        // `(self.account_opening_date or fields.Date.start_of(fields.Date.context_today(self), 'year')) - timedelta(days=1)`
        let opening_date = recs.get("account_opening_date").await?.as_date();
        let today = fields_temporal::date_context_today(recs, None).await?;
        let base_date = opening_date.unwrap_or(fields_temporal::start_of(today, "year")?);
        let date = base_date
            .pred_opt()
            .ok_or_else(|| OdooError::internal("the opening move date is out of range"))?;
        Ok(Ret::Value(v!({
            "ref": "Opening Journal Entry",
            "company_id": recs.id()?.to_value(),
            "journal_id": id_or_false(&default_journal)?,
            "date": Value::Date(date),
        })))
    }
}

odoo_orm::method! {
    /// `opening_move_posted(self)` (company.py:987): returns true if this
    /// company has an opening account move and this move is posted.
    pub async fn opening_move_posted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let opening_move = recs.recs("account_opening_move_id").await?;
        let posted = !opening_move.is_empty() && opening_move.get("state").await? == v!("posted");
        Ok(Ret::Value(Value::Bool(posted)))
    }
}

odoo_orm::method! {
    /// `get_unaffected_earnings_account(self)` (company.py:991): returns the
    /// unaffected earnings account for this company, creating one if none has
    /// yet been defined.
    pub async fn get_unaffected_earnings_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let unaffected_earnings_type = "equity_unaffected";
        let account_model = recs.model("account.account").with_company(recs).await?;
        let check_domain = ret_value(
            account_model
                .call("_check_company_domain", &[rec_ids_value(recs)?], &Object::new())
                .await?,
            "_check_company_domain",
        )?;
        let mut domain: Vec<Value> = check_domain.as_slice().unwrap_or(&[]).to_vec();
        domain.push(v!(["account_type", "=", unaffected_earnings_type]));
        let account = account_model.search(&Value::from_vec(domain), 0, Some(1), None).await?;
        if !account.is_empty() {
            return Ok(Ret::Records(account));
        }
        // Do not assume '999999' doesn't exist since the user might have created such an account
        // manually.
        let mut code = 999999i64;
        loop {
            let mut domain: Vec<Value> = check_domain.as_slice().unwrap_or(&[]).to_vec();
            domain.push(v!(["code", "=", code.to_string()]));
            let exists = account_model
                .with_context(vals! {"active_test": false})
                .search_count(&Value::from_vec(domain), Some(1))
                .await?;
            if exists == 0 {
                break;
            }
            code -= 1;
        }
        let load_records_data = v!([
            v!({
                "xml_id": format!("account.{}_unaffected_earnings_account", recs.id()?.to_value()),
                "values": v!({
                    "code": code.to_string(),
                    "name": "Profit or Loss Appropriation",
                    "account_type": unaffected_earnings_type,
                    "company_ids": v!([Value::from(commands::link(recs.id()?.as_i64().unwrap_or_default()))]),
                }),
                "noupdate": true,
            })
        ]);
        Ok(Ret::Records(ret_records(
            account_model.call("_load_records", &[load_records_data], &Object::new()).await?,
            "_load_records",
        )?))
    }
}

// ---------------------------------------------------------------------------
// `_update_opening_move` (company.py:1023).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_update_opening_move(self, to_update)` (company.py:1023): create or
    /// update the opening move for the accounts passed as parameter.
    ///
    /// :param to_update: A dictionary mapping each account with a tuple
    ///   (debit, credit). A separated opening line is created for both fields.
    ///   A None value on debit/credit means the corresponding line will not be
    ///   updated. In the port the dictionary is an object keyed by account id
    ///   (a recordset cannot be a dict key through a dynamic call, contract
    ///   §13) — the shape `_load_precommit_update_opening_move` builds.
    pub async fn _update_opening_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let to_update: Value = p.get("to_update", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;

        // Don't allow to modify the opening move if not in draft.
        let opening_move = recs.recs("account_opening_move_id").await?;
        if !opening_move.is_empty() && opening_move.get("state").await? != v!("draft") {
            let name = opening_move.get("name").await?;
            return Err(OdooError::user(format!(
                "You cannot import the \"openning_balance\" if the opening move ({name}) is already posted. \
                 If you are absolutely sure you want to modify the opening balance of your accounts, \
                 reset the move to draft."
            )));
        }

        // Decode the existing opening move (company.py:1073): the lines
        // grouped by (account, side). Python groups with
        // `grouped(lambda line: (line.account_id, 'debit' if ...))`; the port
        // keys the group map by (account id, side).
        let empty_aml = recs.model("account.move.line");
        let mut corresponding_lines_per_account: HashMap<(i64, String), Records> = HashMap::new();
        let lines = opening_move.recs("line_ids").await?;
        for line in lines.iter() {
            let account = line.recs("account_id").await?;
            let balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
            let amount_currency = line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
            let side = if balance > 0.0 || amount_currency > 0.0 { "debit" } else { "credit" };
            let key = (account.ids().first().and_then(|id| id.as_i64()).unwrap_or_default(), side.to_string());
            let entry = corresponding_lines_per_account.entry(key).or_insert_with(|| empty_aml.clone());
            *entry = entry.concat_one(&line)?;
        }

        // Update the opening move's lines.
        let balancing_account = ret_records(
            recs.call("get_unaffected_earnings_account", &[], &Object::new()).await?,
            "get_unaffected_earnings_account",
        )?;
        let company_currency = recs.recs("currency_id").await?;
        let mut ctx = OpeningMoveContext {
            recs: recs.clone(),
            company_currency,
            conversion_date: Value::Bool(false),
            corresponding_lines_per_account,
            balancing_account,
            open_balance: 0.0,
        };
        let balancing_id = ctx.balancing_account.ids().first().and_then(|id| id.as_i64()).unwrap_or_default();
        let credit_lines = ctx
            .corresponding_lines_per_account
            .get(&(balancing_id, "credit".to_string()))
            .cloned()
            .unwrap_or_else(|| ctx.recs.model("account.move.line"));
        let debit_lines = ctx
            .corresponding_lines_per_account
            .get(&(balancing_id, "debit".to_string()))
            .cloned()
            .unwrap_or_else(|| ctx.recs.model("account.move.line"));
        ctx.open_balance = sum_of_mapped(&credit_lines, "credit").await? - sum_of_mapped(&debit_lines, "debit").await?;

        let mut commands: Vec<Value> = Vec::new();
        let mut move_values = Object::new();
        if opening_move.is_empty() {
            let defaults = call_object(recs, "_get_default_opening_move_values", &[], &Object::new()).await?;
            move_values = defaults;
        }
        ctx.conversion_date = move_values.get("date").cloned().unwrap_or(Value::Bool(false));

        // Python: `for account, (debit, credit) in to_update.items():` — the
        // port reads the object of account ids the caller builds.
        let to_update_object = to_update
            .as_object()
            .ok_or_else(|| OdooError::internal("_update_opening_move expects an object of {account_id: [debit, credit]}"))?;
        for (account_id_key, pair) in to_update_object {
            let account_id: i64 = account_id_key
                .parse()
                .map_err(|_| OdooError::internal(format!("{account_id_key:?} is not an account id")))?;
            let account = recs.model("account.account").browse(vec![Id::Db(account_id)]);
            let (debit_value, credit_value) = pair
                .as_slice()
                .and_then(|items| Some((items.first()?, items.get(1)?)))
                .ok_or_else(|| OdooError::internal("_update_opening_move expects [debit, credit] pairs"))?;
            // Python: `if debit is not None:` — `null`/`false` stand for None
            // through the dynamic call.
            if let Some(debit) = optional_float(debit_value) {
                commands.extend(ctx.update_vals(&account, "debit", debit, false).await?);
            }
            if let Some(credit) = optional_float(credit_value) {
                commands.extend(ctx.update_vals(&account, "credit", -credit, false).await?);
            }
        }

        commands.extend(ctx.update_vals(&ctx.balancing_account.clone(), "debit", (-ctx.open_balance).max(0.0), true).await?);
        commands.extend(ctx.update_vals(&ctx.balancing_account.clone(), "credit", -ctx.open_balance.max(0.0), true).await?);

        // Nothing to do.
        if commands.is_empty() {
            return Ok(Ret::None);
        }

        move_values.insert("line_ids".to_string(), Value::from_vec(commands));
        if !opening_move.is_empty() {
            opening_move.write(move_values).await?;
        } else {
            let created = recs.model("account.move").create(vec![move_values]).await?;
            recs.set("account_opening_move_id", id_or_false(&created)?).await?;
        }
        Ok(Ret::None)
    }
}

/// A debit/credit entry of `to_update`: `null`/`false` stand for Python's
/// `None` through the dynamic call.
fn optional_float(value: &Value) -> Option<f64> {
    if value.is_null() || !value.is_truthy() {
        return None;
    }
    value.to_f64()
}

/// Python `sum(recordset.mapped(field))`: the sum of the float values.
async fn sum_of_mapped(recs: &Records, field: &str) -> OdooResult<f64> {
    let mut total = 0.0f64;
    for value in recs.mapped(field).await? {
        total += value.to_f64().unwrap_or(0.0);
    }
    Ok(total)
}

/// The state the two generator functions `del_lines` / `update_vals`
/// (company.py:1041-1070) close over; the port carries it explicitly.
struct OpeningMoveContext {
    recs: Records,
    company_currency: Records,
    conversion_date: Value,
    corresponding_lines_per_account: HashMap<(i64, String), Records>,
    balancing_account: Records,
    open_balance: f64,
}

impl OpeningMoveContext {
    /// `del_lines(lines)` (company.py:1041).
    async fn del_lines(&mut self, lines: &Records) -> OdooResult<Vec<Value>> {
        let mut commands = Vec::new();
        for line in lines.iter() {
            let balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
            self.open_balance -= balance;
            commands.push(Value::from(commands::delete(line.id()?.as_i64().unwrap_or_default())));
        }
        Ok(commands)
    }

    /// `update_vals(account, side, balance, balancing=False)` (company.py:1047).
    async fn update_vals(&mut self, account: &Records, side: &str, balance: f64, balancing: bool) -> OdooResult<Vec<Value>> {
        let mut commands = Vec::new();
        let account_id = account.ids().first().and_then(|id| id.as_i64()).unwrap_or_default();
        let corresponding_lines = self
            .corresponding_lines_per_account
            .get(&(account_id, side.to_string()))
            .cloned()
            .unwrap_or_else(|| self.recs.model("account.move.line"));
        let currency = {
            let account_currency = account.recs("currency_id").await?;
            if account_currency.is_empty() {
                self.company_currency.clone()
            } else {
                account_currency
            }
        };
        // `balance if balancing else self.currency_id._convert(balance, currency, date=conversion_date)`
        let amount_currency = if balancing {
            balance
        } else {
            currency_convert(&self.company_currency, balance, &currency, &self.conversion_date).await?
        };
        self.open_balance += balance;
        if currency_is_zero(&self.company_currency, balance).await? {
            commands.extend(self.del_lines(&corresponding_lines).await?);
        } else if !corresponding_lines.is_empty() {
            let line_to_update = corresponding_lines.at(0)?;
            let line_balance = line_to_update.get("balance").await?.to_f64().unwrap_or(0.0);
            self.open_balance -= line_balance;
            commands.push(Value::from(commands::update(
                db_id(&line_to_update.id()?)?,
                vals! {"balance": balance, "amount_currency": amount_currency},
            )));
            commands.extend(self.del_lines(&corresponding_lines.slice(1, None)).await?);
        } else {
            let name = if balancing { v!("Automatic Balancing Line") } else { v!("Opening balance") };
            commands.push(Value::from(commands::create(vals! {
                "name": name,
                "account_id": id_or_false(account)?,
                "balance": balance,
                "amount_currency": amount_currency,
                "currency_id": id_or_false(&currency)?,
            })));
        }
        Ok(commands)
    }
}

/// `currency._convert(from_amount=.., to_currency=.., date=..)` (the
/// `res_currency._convert` call of company.py:1051; the recordset arguments
/// travel as ids, the RPC convention of the dynamic calls).
async fn currency_convert(currency: &Records, from_amount: f64, to_currency: &Records, date: &Value) -> OdooResult<f64> {
    let single_id_or_null = |recs: &Records| -> Value {
        match recs.ids().first() {
            Some(id) => Value::Int(db_id(id).unwrap_or_default()),
            None => Value::Null,
        }
    };
    let kwargs = vals! {
        "date": date.clone(),
    };
    let ret = currency
        .call("_convert", &[Value::from(from_amount), single_id_or_null(to_currency)], &kwargs)
        .await?;
    ret_value(ret, "currency._convert")?
        .to_f64()
        .ok_or_else(|| OdooError::internal("currency._convert did not return a float"))
}

/// `currency.is_zero(amount)` (the dynamic call of company.py:1053).
async fn currency_is_zero(currency: &Records, amount: f64) -> OdooResult<bool> {
    let ret = currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?;
    Ok(ret_value(ret, "currency.is_zero")?.is_truthy())
}
