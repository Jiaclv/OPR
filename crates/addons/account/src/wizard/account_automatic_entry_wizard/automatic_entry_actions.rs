//! Port of `odoo/addons/account/wizard/account_automatic_entry_wizard.py`
//! (unit account-wiz-account_automatic_entry_wizard), part 2: the transfer
//! utils and the move-dict builders — `_get_cut_off_label_format`,
//! `_format_move_link`, `_format_strings`, the transfer logs, the
//! change-account and change-period vals builders, the `_compute_move_data` /
//! `_compute_preview_move_data` JSON fields and the `do_action` flow.

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_to_string;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{
    call_recs, command_create, currency_convert, currency_is_zero, currency_round, format_braces,
    html_escape_str, ids_list_value_of, ids_of_value, json_dumps, json_loads, key_string, m2o_id_value,
    percent_substitute, percent_substitute_pos, py_and, py_or, rec_ids_value_of, ret_opt_value, ret_value,
    unique_recs,
};
use super::automatic_entry::{map_get, object_slot, slot, sum_mapped_floats};

use odoo_orm::identifiers::Id;

// ---------------------------------------------------------------------------
// TRANSFER UTILS
// ---------------------------------------------------------------------------

method! {
    /// `_get_cut_off_label_format(self)` (account_automatic_entry_wizard.py:165):
    /// get the translated format string used in cut-off labels.
    pub async fn _get_cut_off_label_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        if recs.get("percentage").await?.to_f64().unwrap_or(0.0) == 100.0 {
            Ok(Ret::Value(v!("Cut-off {label}")))
        } else {
            Ok(Ret::Value(v!("Cut-off {label} {percent}%")))
        }
    }
}

method! {
    /// `_format_move_link(self, move)` (account_automatic_entry_wizard.py:537).
    pub async fn _format_move_link(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_ids: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        // `move._get_html_link()`
        let move_ = recs.model("account.move").browse(ids_of_value(&move_ids));
        ret_value(
            move_.call("_get_html_link", &[], &Object::new()).await?,
            "mail.thread._get_html_link",
        )
        .map(Ret::Value)
    }
}

method! {
    /// `_format_strings(self, string, move, amount=None, account_source_name='')`
    /// (account_automatic_entry_wizard.py:540): the named placeholders of the
    /// template filled with the data of ``move``.
    pub async fn _format_strings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let string: String = p.opt("string")?
            .ok_or_else(|| OdooError::internal("_format_strings() missing 1 required positional argument: 'string'"))?;
        let move_ids: Value = p.get("move", Value::Bool(false))?;
        let amount: Option<f64> = p.opt("amount")?;
        let account_source_name: String = p.get("account_source_name", String::new())?;
        p.done()?;
        let move_ = recs.model("account.move").browse(ids_of_value(&move_ids));

        // `label=move.name or _('Adjusting Entry')`
        let label = py_or(&move_.get("name").await?, &v!("Adjusting Entry")).to_string();
        // `percent=float_repr(self.percentage, 2)`
        let percentage = recs.get("percentage").await?.to_f64().unwrap_or(0.0);
        let percent = odoo_tools::float_utils::float_repr(percentage, 2)?;
        let name = move_.get("name").await?.to_string();
        let id = move_.get("id").await?.to_string();
        // `amount=formatLang(self.env, abs(amount), currency_obj=self.company_id.currency_id) if amount else ''`
        let amount_string = match amount {
            Some(amount) => {
                let currency = recs.recs("company_id").await?.recs("currency_id").await?;
                odoo_orm::lang::format_lang(
                    recs,
                    &Value::from(amount.abs()),
                    2,
                    true,
                    None,
                    Some(&currency),
                    odoo_tools::misc::lang::RoundingMethod::HalfEven,
                    "decimals",
                )
                .await?
            }
            None => String::new(),
        };
        // `debit_credit=amount < 0 and _('C') or _('D') if amount else None`
        let debit_credit = match amount {
            Some(amount) => {
                let debit_credit = if amount < 0.0 { "C" } else { "D" };
                Value::from(debit_credit).to_string()
            }
            None => String::new(),
        };
        // `link=self._format_move_link(move)`
        let link = ret_value(
            recs.call("_format_move_link", &[move_ids.clone()], &Object::new()).await?,
            "_format_move_link",
        )?
        .to_string();
        // `date=format_date(self.env, move.date)`
        let date = odoo_orm::lang::format_date(recs, &move_.get("date").await?, None, None).await?;
        // `new_date=self.date and format_date(self.env, self.date) or _('[Not set]')`
        let date_value = recs.get("date").await?;
        let new_date = if date_value.is_truthy() {
            odoo_orm::lang::format_date(recs, &date_value, None, None).await?
        } else {
            "[Not set]".to_string()
        };
        let account_target_name = recs.recs("destination_account_id").await?.get("display_name").await?.to_string();

        let formatted = format_braces(
            &string,
            &[
                ("label", label),
                ("percent", percent),
                ("name", name),
                ("id", id),
                ("amount", amount_string),
                ("debit_credit", debit_credit),
                ("link", link),
                ("date", date),
                ("new_date", new_date),
                ("account_source_name", account_source_name),
                ("account_target_name", account_target_name),
            ],
        )?;
        Ok(Ret::Value(Value::from(formatted)))
    }
}

/// The record of the id a serialized log key carries (`{move_id: ...}` /
/// `{account_id: ...}`; the Python dicts are keyed by recordsets).
fn record_of_key(recs: &Records, key: &str, model: &str) -> OdooResult<Records> {
    let id: i64 = key.parse().map_err(|_| OdooError::internal(format!("invalid record key {key:?}")))?;
    Ok(recs.model(model).browse(vec![Id::Db(id)]))
}

method! {
    /// `_format_new_transfer_move_log(self, acc_transfer_per_move)`
    /// (account_automatic_entry_wizard.py:504): the log of the transfer
    /// written on the target move. `acc_transfer_per_move` travels as
    /// `{move_id: {account_id: balance}}` (the Python dict is keyed by
    /// recordsets).
    pub async fn _format_new_transfer_move_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let acc_transfer_per_move: Object = p.get("acc_transfer_per_move", Object::new())?;
        p.done()?;
        recs.ensure_one()?;
        let destination = recs.recs("destination_account_id").await?;

        // `transfer_format = Markup("<li>%s, <strong>%%(account_source_name)s</strong></li>") %
        //  _("{amount} ({debit_credit}) from {link}")` — the Markup `% str`
        // escapes the value (no-op here) and turns `%%` into `%`
        let transfer_format = percent_substitute_pos(
            "<li>%s, <strong>%%(account_source_name)s</strong></li>",
            &[html_escape_str("{amount} ({debit_credit}) from {link}")],
        )?;
        let mut items: Vec<String> = Vec::new();
        for (move_id, balances_per_account) in &acc_transfer_per_move {
            let move_ = record_of_key(recs, move_id, "account.move")?;
            for (account_id, balance) in balances_per_account.as_object().unwrap_or(&Object::new()) {
                let account = record_of_key(recs, account_id, "account.account")?;
                // `if account != self.destination_account_id  # Otherwise, logging it here is confusing for the user`
                if account == destination {
                    continue;
                }
                let balance = balance.to_f64().ok_or_else(|| OdooError::internal("balance is not a float"))?;
                // `transfer_format % {"account_source_name": account.display_name}`
                let template = percent_substitute(
                    &transfer_format,
                    &[("account_source_name", html_escape_str(&account.get("display_name").await?.to_string()))],
                )?;
                items.push(
                    ret_value(
                        recs.call(
                            "_format_strings",
                            &[Value::from(template.as_str()), rec_ids_value_of(&move_)?, Value::from(balance)],
                            &Object::new(),
                        )
                        .await?,
                        "_format_strings",
                    )?
                    .to_string(),
                );
            }
        }
        // `Markup("<strong>%s</strong>") % self.destination_account_id.display_name`
        let destination_display = destination.get("display_name").await?.to_string();
        let destination_markup = format!("<strong>{}</strong>", html_escape_str(&destination_display));
        // `_("This entry transfers the following amounts to %(destination)s", destination=...)`
        let head = percent_substitute("This entry transfers the following amounts to %(destination)s", &[(
            "destination",
            destination_markup,
        )])?;
        // `Markup("<ul>%(transfer_logs)s</ul>") % {"transfer_logs": Markup().join([...])}`
        let tail = percent_substitute("<ul>%(transfer_logs)s</ul>", &[("transfer_logs", items.join(""))])?;
        Ok(Ret::Value(Value::from(format!("{head}{tail}"))))
    }
}

method! {
    /// `_format_transfer_source_log(self, balances_per_account, transfer_move)`
    /// (account_automatic_entry_wizard.py:522): the log of the transfer
    /// written on a source move. `balances_per_account` travels as
    /// `{account_id: balance}` (the Python dict is keyed by recordsets).
    pub async fn _format_transfer_source_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let balances_per_account: Object = p.get("balances_per_account", Object::new())?;
        let transfer_move_ids: Value = p.get("transfer_move", Value::Bool(false))?;
        p.done()?;
        if balances_per_account.is_empty() {
            return Ok(Ret::None);
        }
        let destination = recs.recs("destination_account_id").await?;
        let transfer_move = recs.model("account.move").browse(ids_of_value(&transfer_move_ids));

        let mut items: Vec<String> = Vec::new();
        for (account_id, balance) in &balances_per_account {
            let account = record_of_key(recs, account_id, "account.account")?;
            if account == destination {
                continue;
            }
            let balance = balance.to_f64().ok_or_else(|| OdooError::internal("balance is not a float"))?;
            let formatted = ret_value(
                recs.call(
                    "_format_strings",
                    &[
                        v!(
                            "{amount} ({debit_credit}) from <strong>{account_source_name}</strong> were transferred to <strong>{account_target_name}</strong> by {link}"
                        ),
                        rec_ids_value_of(&transfer_move)?,
                        Value::from(balance),
                        account.get("display_name").await?,
                    ],
                    &Object::new(),
                )
                .await?,
                "_format_strings",
            )?
            .to_string();
            items.push(format!("<li>{formatted}</li>"));
        }
        Ok(Ret::Value(Value::from(format!("<ul>{}</ul>", items.join("")))))
    }
}

// ---------------------------------------------------------------------------
// The move-dict builders.
// ---------------------------------------------------------------------------

method! {
    /// `_get_move_dict_vals_change_account(self)` (account_automatic_entry_wizard.py:170):
    /// the vals of the transfer entry of `change_account`.
    pub async fn _get_move_dict_vals_change_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let destination = recs.recs("destination_account_id").await?;
        let destination_currency = destination.recs("currency_id").await?;
        let company = recs.recs("company_id").await?;
        let company_currency = company.recs("currency_id").await?;
        let lines = recs.recs("move_line_ids").await?;

        // Group data from selected move lines. Python keys the defaultdicts
        // by recordsets; the port keys them by the canonical string of the
        // record ids.
        struct Counterpart {
            partner_id: Value,
            currency: Records,
            amount_currency: f64,
            balance: f64,
            analytic_distribution: Object,
        }
        let mut counterpart_balances: Vec<(String, Counterpart)> = Vec::new();
        let mut counterpart_distribution: Vec<(String, Object)> = Vec::new();
        struct SourceGroup {
            partner_id: Value,
            currency: Records,
            account: Records,
            distribution: Value,
            line_ids: Vec<Id>,
        }
        let mut grouped_source_lines: Vec<(String, SourceGroup)> = Vec::new();

        for line in lines.iter() {
            if line.recs("account_id").await? == destination {
                continue;
            }
            let line_currency = line.recs("currency_id").await?;
            let line_partner_id = m2o_id_value(&line.recs("partner_id").await?);
            let mut counterpart_currency = line_currency.clone();
            let mut counterpart_amount_currency = line.get("amount_currency").await?.to_f64().unwrap_or(0.0);
            // `if self.destination_account_id.currency_id and ... != self.company_id.currency_id`
            if !destination_currency.is_empty() && destination_currency != company_currency {
                counterpart_currency = destination_currency.clone();
                counterpart_amount_currency = currency_convert(
                    &company_currency,
                    line.get("balance").await?.to_f64().unwrap_or(0.0),
                    &destination_currency,
                    &company,
                    &line.get("date").await?,
                )
                .await?;
            }
            let grouping_key = key_string(&Value::from_vec([
                line_partner_id.clone(),
                m2o_id_value(&counterpart_currency),
            ]));
            {
                let entry = slot(&mut counterpart_balances, &grouping_key, || Counterpart {
                    partner_id: line_partner_id.clone(),
                    currency: counterpart_currency.clone(),
                    amount_currency: 0.0,
                    balance: 0.0,
                    analytic_distribution: Object::new(),
                });
                entry.amount_currency += counterpart_amount_currency;
                entry.balance += line.get("balance").await?.to_f64().unwrap_or(0.0);
            }
            // `if line.analytic_distribution:` — the prorata of the analytic
            // distribution over the lines
            let distribution = line.get("analytic_distribution").await?;
            if distribution.is_truthy() {
                let distribution_object = distribution.as_object().cloned().unwrap_or_default();
                let distribution_values = object_slot(&mut counterpart_distribution, &grouping_key);
                for (account_id, share) in &distribution_object {
                    let share = share.to_f64().ok_or_else(|| OdooError::internal("analytic share is not a float"))?;
                    let previous = distribution_values.get(account_id).and_then(Value::to_f64).unwrap_or(0.0);
                    // `(line.balance * distribution + distribution_values.get(account_id, 0) * 100) / 100`
                    let total = (line.get("balance").await?.to_f64().unwrap_or(0.0) * share + previous * 100.0) / 100.0;
                    distribution_values.insert(account_id.clone(), Value::from(total));
                }
                // `counterpart_balances[grouping_key]['analytic_distribution'] =
                //  counterpart_distribution_amount[grouping_key] or {}`
                let distribution_values = map_get(&counterpart_distribution, &grouping_key).cloned().unwrap_or_default();
                if let Some(entry) = counterpart_balances.iter_mut().find(|(key, _)| *key == grouping_key) {
                    entry.1.analytic_distribution =
                        py_or(&Value::Object(distribution_values), &v!({})).as_object().cloned().unwrap_or_default();
                }
            }
            // `grouped_source_lines[(partner, currency, account, dist or None)] += line`
            let account = line.recs("account_id").await?;
            let distribution_key =
                py_and(&distribution.clone(), &Value::Object(distribution.as_object().cloned().unwrap_or_default()));
            let source_key = key_string(&Value::from_vec([
                line_partner_id.clone(),
                m2o_id_value(&line_currency),
                m2o_id_value(&account),
                distribution_key.clone(),
            ]));
            let group = slot(&mut grouped_source_lines, &source_key, || SourceGroup {
                partner_id: line_partner_id.clone(),
                currency: line_currency.clone(),
                account: account.clone(),
                distribution: distribution_key.clone(),
                line_ids: Vec::new(),
            });
            group.line_ids.extend(line.ids().iter().cloned());
        }

        let mut line_vals: Vec<Object> = Vec::new();

        // Generate counterpart lines' vals
        if !counterpart_balances.is_empty() {
            // `source_accounts = self.move_line_ids.mapped('account_id')` —
            // Python's `mapped` keeps duplicates; the port reads the ids per
            // line and browses the distinct ones for the label
            let source_account_ids = lines.mapped("account_id").await?;
            let source_accounts = recs
                .model("account.account")
                .browse(ids_of_value(&Value::from_vec(source_account_ids.iter().filter(|id| id.is_truthy()).cloned().collect::<Vec<_>>())));
            // `len(source_accounts) == 1 and _("Transfer from %s",
            // source_accounts.display_name) or _("Transfer counterpart")`
            let counterpart_label = if source_account_ids.len() == 1 {
                Value::from(format!("Transfer from {}", source_accounts.at(0)?.get("display_name").await?.to_string()))
            } else {
                v!("Transfer counterpart")
            };
            for (_grouping_key, counterpart) in counterpart_balances {
                // the prorata of each account over the total balance
                let mut analytic_distribution = Object::new();
                for (account_id, distribution_amount) in &counterpart.analytic_distribution {
                    let amount = distribution_amount.to_f64().unwrap_or(0.0);
                    let share = if currency_is_zero(&counterpart.currency, counterpart.balance).await? {
                        100.0
                    } else {
                        100.0 * amount / counterpart.balance
                    };
                    analytic_distribution.insert(account_id.clone(), Value::from(share));
                }
                let not_zero = !currency_is_zero(&counterpart.currency, counterpart.amount_currency).await?
                    || !currency_is_zero(&company_currency, counterpart.balance).await?;
                if not_zero {
                    let balance = counterpart.balance;
                    let mut vals = Object::new();
                    vals.insert("name".to_string(), counterpart_label.clone());
                    // `balance > 0 and self.company_id.currency_id.round(balance) or 0`
                    vals.insert(
                        "debit".to_string(),
                        if balance > 0.0 {
                            Value::from(currency_round(&company_currency, balance).await?)
                        } else {
                            v!(0)
                        },
                    );
                    // `balance < 0 and self.company_id.currency_id.round(-balance) or 0`
                    vals.insert(
                        "credit".to_string(),
                        if balance < 0.0 {
                            Value::from(currency_round(&company_currency, -balance).await?)
                        } else {
                            v!(0)
                        },
                    );
                    vals.insert("account_id".to_string(), m2o_id_value(&destination));
                    // `counterpart_partner.id or None`
                    vals.insert("partner_id".to_string(), py_or(&counterpart.partner_id, &Value::Null));
                    // `counterpart_currency.round((balance < 0 and -1 or 1) * abs(amount_currency)) or 0`
                    vals.insert(
                        "amount_currency".to_string(),
                        py_or(
                            &Value::from(currency_round(
                                &counterpart.currency,
                                (if balance < 0.0 { -1.0 } else { 1.0 }) * counterpart.amount_currency.abs(),
                            )
                            .await?),
                            &v!(0),
                        ),
                    );
                    vals.insert("currency_id".to_string(), m2o_id_value(&counterpart.currency));
                    vals.insert("analytic_distribution".to_string(), Value::Object(analytic_distribution));
                    line_vals.push(vals);
                }
            }
        }

        // Generate change_account lines' vals
        for (_source_key, group) in grouped_source_lines {
            let group_lines = recs.model("account.move.line").browse(group.line_ids.clone()).with_prefetch(None);
            let account_balance = sum_mapped_floats(&group_lines, "balance").await?;
            if !currency_is_zero(&company_currency, account_balance).await? {
                let amounts = sum_mapped_floats(&group_lines, "amount_currency").await?;
                let account_amount_currency = currency_round(&group.currency, amounts).await?;
                let mut vals = Object::new();
                // `_('Transfer to %s', self.destination_account_id.display_name or _('[Not set]'))`
                let destination_display = destination.get("display_name").await?;
                vals.insert(
                    "name".to_string(),
                    Value::from(format!(
                        "Transfer to {}",
                        py_or(&destination_display, &v!("[Not set]")).to_string()
                    )),
                );
                // `account_balance < 0 and self.company_id.currency_id.round(-account_balance) or 0`
                vals.insert(
                    "debit".to_string(),
                    if account_balance < 0.0 {
                        Value::from(currency_round(&company_currency, -account_balance).await?)
                    } else {
                        v!(0)
                    },
                );
                // `account_balance > 0 and self.company_id.currency_id.round(account_balance) or 0`
                vals.insert(
                    "credit".to_string(),
                    if account_balance > 0.0 {
                        Value::from(currency_round(&company_currency, account_balance).await?)
                    } else {
                        v!(0)
                    },
                );
                vals.insert("account_id".to_string(), m2o_id_value(&group.account));
                vals.insert("partner_id".to_string(), py_or(&group.partner_id, &Value::Null));
                vals.insert("currency_id".to_string(), m2o_id_value(&group.currency));
                vals.insert(
                    "amount_currency".to_string(),
                    Value::from((if account_balance > 0.0 { -1.0 } else { 1.0 }) * account_amount_currency.abs()),
                );
                // `analytic_distribution and dict(analytic_distribution)`
                vals.insert("analytic_distribution".to_string(), group.distribution);
                line_vals.push(vals);
            }
        }

        // Get the lowest child company based on accounts used to avoid access error
        let account_ids: Vec<Value> = line_vals
            .iter()
            .filter_map(|line| line.get("account_id").cloned())
            .filter(|account_id| account_id.is_truthy())
            .collect();
        let accounts = recs.model("account.account").browse(ids_of_value(&Value::from_vec(account_ids)));
        // `accounts.company_ids` — the multi many2one read (no duplicates)
        let all_companies = unique_recs(&accounts.recs("company_ids").await?).with_prefetch(None);
        let env_company = recs.env().company().await?;
        let mut filtered_ids: Vec<Id> = Vec::new();
        for company in all_companies.iter() {
            // `self.env.company in c.parent_ids`
            if company.recs("parent_ids").await?.contains(&env_company)? {
                filtered_ids.extend(company.ids().iter().cloned());
            }
        }
        let companies = all_companies.browse(filtered_ids).union_one(&env_company)?;
        // `max(companies, key=lambda company: len(company.parent_ids))` — the
        // first maximum, like Python
        let mut best: Option<(usize, Records)> = None;
        for company in companies.iter() {
            let parents = company.recs("parent_ids").await?.len();
            if best.as_ref().is_none_or(|(best_parents, _)| parents > *best_parents) {
                best = Some((parents, company));
            }
        }
        let lowest_child_company =
            best.map(|(_, company)| company).ok_or_else(|| OdooError::internal("max() arg is an empty sequence"))?;

        let journal = recs.recs("journal_id").await?;
        let currency_id = py_or(
            &m2o_id_value(&journal.recs("currency_id").await?),
            &m2o_id_value(&journal.recs("company_id").await?.recs("currency_id").await?),
        );
        let destination_display = destination.get("display_name").await?;
        let mut move_vals = Object::new();
        move_vals.insert("currency_id".to_string(), currency_id);
        move_vals.insert("move_type".to_string(), v!("entry"));
        move_vals.insert("name".to_string(), v!("/"));
        move_vals.insert("journal_id".to_string(), m2o_id_value(&journal));
        move_vals.insert("company_id".to_string(), m2o_id_value(&lowest_child_company));
        move_vals.insert("date".to_string(), date_to_string(&recs.get("date").await?)?);
        // `self.destination_account_id.display_name and _("Transfer entry to %s", ...)`
        move_vals.insert(
            "ref".to_string(),
            py_and(
                &destination_display.clone(),
                &Value::from(format!("Transfer entry to {}", py_or(&destination_display, &v!("")).to_string())),
            ),
        );
        move_vals.insert(
            "line_ids".to_string(),
            Value::from_vec(line_vals.into_iter().map(command_create).collect::<Vec<_>>()),
        );
        Ok(Ret::Value(Value::from_vec([Value::Object(move_vals)])))
    }
}

method! {
    /// `_get_move_line_dict_vals_change_period(self, aml, date)`
    /// (account_automatic_entry_wizard.py:263): the two counterpart lines of
    /// one journal item (`date` is `"new_date"` or the ISO date of the
    /// accrual entry).
    pub async fn _get_move_line_dict_vals_change_period(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aml_ids: Value = p.get("aml", Value::Bool(false))?;
        let date: String = p.get("date", String::new())?;
        p.done()?;
        recs.ensure_one()?;
        let aml = recs.model("account.move.line").browse(ids_of_value(&aml_ids));
        // account.move.line data
        let accrual_account = if recs.get("account_type").await? == v!("income") {
            recs.recs("revenue_accrual_account").await?
        } else {
            recs.recs("expense_accrual_account").await?
        };
        let company_currency = aml.recs("company_id").await?.recs("currency_id").await?;
        let percentage = recs.get("percentage").await?.to_f64().unwrap_or(0.0) / 100.0;
        let reported_debit =
            currency_round(&company_currency, percentage * aml.get("debit").await?.to_f64().unwrap_or(0.0)).await?;
        let reported_credit =
            currency_round(&company_currency, percentage * aml.get("credit").await?.to_f64().unwrap_or(0.0)).await?;
        let currency = aml.recs("currency_id").await?;
        let reported_amount_currency = currency_round(
            &currency,
            percentage * aml.get("amount_currency").await?.to_f64().unwrap_or(0.0),
        )
        .await?;
        let name = ret_value(
            recs.call(
                "_format_strings",
                &[
                    ret_value(recs.call("_get_cut_off_label_format", &[], &Object::new()).await?, "_get_cut_off_label_format")?,
                    rec_ids_value_of(&aml.recs("move_id").await?)?,
                ],
                &Object::new(),
            )
            .await?,
            "_format_strings",
        )?
        .to_string();

        let currency_id = m2o_id_value(&currency);
        let account_id = m2o_id_value(&aml.recs("account_id").await?);
        let partner_id = m2o_id_value(&aml.recs("partner_id").await?);
        let analytic_distribution = aml.get("analytic_distribution").await?;
        // the (debit, credit, amount_currency, account) of the two lines: on
        // the new-date move the source line keeps its direction and the
        // accrual line reverses it; on the accrual moves it is the opposite
        let (first, second) = if date == "new_date" {
            (
                (reported_debit, reported_credit, reported_amount_currency, account_id.clone()),
                (reported_credit, reported_debit, -reported_amount_currency, m2o_id_value(&accrual_account)),
            )
        } else {
            (
                (reported_credit, reported_debit, -reported_amount_currency, account_id.clone()),
                (reported_debit, reported_credit, reported_amount_currency, m2o_id_value(&accrual_account)),
            )
        };
        let line_vals = |debit: f64, credit: f64, amount_currency: f64, account_id: Value| {
            let mut vals = Object::new();
            vals.insert("name".to_string(), Value::from(name.clone()));
            vals.insert("debit".to_string(), Value::from(debit));
            vals.insert("credit".to_string(), Value::from(credit));
            vals.insert("amount_currency".to_string(), Value::from(amount_currency));
            vals.insert("currency_id".to_string(), currency_id.clone());
            vals.insert("account_id".to_string(), account_id);
            vals.insert("partner_id".to_string(), partner_id.clone());
            vals.insert("analytic_distribution".to_string(), analytic_distribution.clone());
            Value::Tuple(vec![v!(0), v!(0), Value::Object(vals)])
        };
        Ok(Ret::Value(Value::from_vec([
            line_vals(first.0, first.1, first.2, first.3),
            line_vals(second.0, second.1, second.2, second.3),
        ])))
    }
}

method! {
    /// `_get_lock_safe_date(self, date)` (account_automatic_entry_wizard.py:317):
    /// the first date the journal sequence accepts.
    pub async fn _get_lock_safe_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let date: Value = p.get("date", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        // Use a reference move in the correct journal because
        // `_get_accounting_date` depends on the journal sequence.
        let reference_move = call_recs(
            recs.model("account.move")
                .call(
                    "new",
                    &[Value::Object(vals! {
                        "journal_id": m2o_id_value(&recs.recs("journal_id").await?),
                        "move_type": "entry",
                        "invoice_date": date.clone(),
                    })],
                    &Object::new(),
                )
                .await?,
            &recs.model("account.move"),
        );
        ret_value(
            reference_move.call("_get_accounting_date", &[date, v!(false)], &Object::new()).await?,
            "account.move._get_accounting_date",
        )
        .map(Ret::Value)
    }
}

method! {
    /// `_get_move_dict_vals_change_period(self)` (account_automatic_entry_wizard.py:322):
    /// the vals of the adjusting entries of `change_period`, grouped by the
    /// lock-safe date of the lines (the `"new_date"` move first, then the
    /// groups in the order of the lines, like the Python `odoo.tools.groupby`).
    pub async fn _get_move_dict_vals_change_period(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let journal = recs.recs("journal_id").await?;
        let currency_id = py_or(
            &m2o_id_value(&journal.recs("currency_id").await?),
            &m2o_id_value(&journal.recs("company_id").await?.recs("currency_id").await?),
        );
        let journal_id = m2o_id_value(&journal);
        // `adjusting_entry_origin_move_ids: self.move_line_ids.move_id.ids` —
        // Python's `mapped` keeps duplicates
        let origin_move_ids = Value::from_vec(
            recs.recs("move_line_ids")
                .await?
                .mapped("move_id")
                .await?
                .into_iter()
                .filter(|id| id.as_i64().is_some())
                .collect::<Vec<_>>(),
        );

        // set the change_period account on the selected journal items
        let ref_format = ret_value(recs.call("_get_cut_off_label_format", &[], &Object::new()).await?, "_get_cut_off_label_format")?;
        let move_dict = |date_display: Value, ref_: String| {
            let mut vals = Object::new();
            vals.insert("currency_id".to_string(), currency_id.clone());
            vals.insert("move_type".to_string(), v!("entry"));
            vals.insert("line_ids".to_string(), v!([]));
            vals.insert("ref".to_string(), Value::from(ref_));
            vals.insert("date".to_string(), date_display);
            vals.insert("journal_id".to_string(), journal_id.clone());
            vals.insert("adjusting_entry_origin_move_ids".to_string(), origin_move_ids.clone());
            vals
        };

        let lines = recs.recs("move_line_ids").await?.with_prefetch(None);
        let mut move_data: Vec<(String, Object)> = Vec::new();
        move_data.push((
            "new_date".to_string(),
            move_dict(
                date_to_string(&recs.get("date").await?)?,
                format_ref(recs, &ref_format, &lines.at(0)?.recs("move_id").await?, None).await?.to_string(),
            ),
        ));
        // complete the account.move data, grouped by lock-safe date (the
        // groups in the order of the lines, like the Python `odoo.tools.groupby`)
        let mut groups: Vec<(String, Vec<Records>)> = Vec::new();
        for line in lines.iter() {
            let date = ret_value(
                recs.call("_get_lock_safe_date", &[line.get("date").await?], &Object::new()).await?,
                "_get_lock_safe_date",
            )?;
            let key = date_to_string(&date)?.to_string();
            slot(&mut groups, &key, Vec::new).push(line);
        }
        for (key, grouped_lines) in &groups {
            let mut amount = 0.0;
            for line in grouped_lines {
                amount += line.get("balance").await?.to_f64().unwrap_or(0.0);
            }
            move_data.push((
                key.clone(),
                move_dict(
                    Value::from(key.clone()),
                    format_ref(recs, &ref_format, &grouped_lines[0].recs("move_id").await?, Some(amount))
                        .await?
                        .to_string(),
                ),
            ));
        }

        // compute the account.move.lines and the total amount per move
        for aml in lines.iter() {
            let lock_safe_date = ret_value(
                recs.call("_get_lock_safe_date", &[aml.get("date").await?], &Object::new()).await?,
                "_get_lock_safe_date",
            )?;
            let lock_safe_key = date_to_string(&lock_safe_date)?.to_string();
            for date_key in ["new_date", lock_safe_key.as_str()] {
                let line_commands = ret_value(
                    recs
                        .call(
                            "_get_move_line_dict_vals_change_period",
                            &[rec_ids_value_of(&aml)?, Value::from(date_key)],
                            &Object::new(),
                        )
                        .await?,
                    "_get_move_line_dict_vals_change_period",
                )?;
                let entry = map_get_mut(&mut move_data, date_key)
                    .ok_or_else(|| OdooError::internal(format!("no move dict for date {date_key:?}")))?;
                let mut line_ids = entry.get("line_ids").and_then(Value::as_slice).unwrap_or(&[]).to_vec();
                line_ids.extend(line_commands.as_slice().unwrap_or(&[]).iter().cloned());
                entry.insert("line_ids".to_string(), Value::from_vec(line_ids));
            }
        }

        Ok(Ret::Value(Value::from_vec(move_data.into_iter().map(|(_, vals)| Value::Object(vals)).collect::<Vec<_>>())))
    }
}

/// The mutable value of ``key`` in an insertion-ordered map.
fn map_get_mut<'a, T>(map: &'a mut [(String, T)], key: &str) -> Option<&'a mut T> {
    map.iter_mut().find(|(existing, _)| existing == key).map(|(_, value)| value)
}

/// `self._format_strings(ref_format, first_move, amount)` — the ref of a
/// change-period move.
async fn format_ref(recs: &Records, ref_format: &Value, first_move: &Records, amount: Option<f64>) -> OdooResult<Value> {
    let mut args = vec![ref_format.clone(), rec_ids_value_of(first_move)?];
    if let Some(amount) = amount {
        args.push(Value::from(amount));
    }
    ret_value(recs.call("_format_strings", &args, &Object::new()).await?, "_format_strings")
}

method! {
    /// `_compute_move_data(self)` (account_automatic_entry_wizard.py:362),
    /// `@api.depends(...)` — the JSON of the moves to create.
    pub async fn _compute_move_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let action = record.get("action").await?;
            if action == v!("change_period") {
                let lines = record.recs("move_line_ids").await?;
                let first_account_type = lines.at(0)?.recs("account_id").await?.get("account_type").await?;
                for line in lines.iter() {
                    if line.recs("account_id").await?.get("account_type").await? != first_account_type {
                        return Err(OdooError::user("All accounts on the lines must be of the same type."));
                    }
                }
            }
            if action == v!("change_period") {
                let move_vals = ret_value(
                    record.call("_get_move_dict_vals_change_period", &[], &Object::new()).await?,
                    "_get_move_dict_vals_change_period",
                )?;
                record.set("move_data", Value::from(json_dumps(&move_vals)?)).await?;
            } else if action == v!("change_account") {
                let move_vals = ret_value(
                    record.call("_get_move_dict_vals_change_account", &[], &Object::new()).await?,
                    "_get_move_dict_vals_change_account",
                )?;
                record.set("move_data", Value::from(json_dumps(&move_vals)?)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_preview_move_data(self)` (account_automatic_entry_wizard.py:373),
    /// `@api.depends('move_data')` — the JSON of the previewer data.
    pub async fn _compute_preview_move_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let mut preview_columns: Vec<Value> = vec![
                v!({"field": "account_id", "label": "Account"}),
                v!({"field": "name", "label": "Label"}),
                v!({"field": "debit", "label": "Debit", "class": "text-end text-nowrap"}),
                v!({"field": "credit", "label": "Credit", "class": "text-end text-nowrap"}),
            ];
            if record.get("action").await? == v!("change_account") {
                preview_columns.insert(2, v!({"field": "partner_id", "label": "Partner"}));
            }

            let move_vals = json_loads(&record.get("move_data").await?)?;
            let items = move_vals.as_slice().unwrap_or(&[]).to_vec();
            let mut preview_vals: Vec<Value> = Vec::new();
            for move_val in items.iter().take(4) {
                preview_vals.push(ret_value(
                    recs.model("account.move")
                        .call(
                            "_move_dict_to_preview_vals",
                            &[
                                move_val.clone(),
                                m2o_id_value(&record.recs("company_id").await?.recs("currency_id").await?),
                            ],
                            &Object::new(),
                        )
                        .await?,
                    "account.move._move_dict_to_preview_vals",
                )?);
            }
            let preview_discarded = std::cmp::max(0i64, items.len() as i64 - preview_vals.len() as i64);

            let mut options = Object::new();
            options.insert(
                "discarded_number".to_string(),
                if preview_discarded != 0 {
                    Value::from(format!("{preview_discarded} moves"))
                } else {
                    Value::Bool(false)
                },
            );
            options.insert("columns".to_string(), Value::from_vec(preview_columns));
            let mut preview = Object::new();
            preview.insert("groups_vals".to_string(), Value::from_vec(preview_vals));
            preview.insert("options".to_string(), Value::Object(options));
            record.set("preview_move_data", Value::from(json_dumps(&Value::Object(preview))?)).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// BUSINESS METHODS
// ---------------------------------------------------------------------------

/// The vals dicts of a serialized `move_vals` argument (`[vals dict, ...]`).
fn vals_list_of(values: Vec<Value>) -> Vec<Object> {
    values.into_iter().map(|item| item.as_object().cloned().unwrap_or_default()).collect()
}

method! {
    /// `do_action(self)` (account_automatic_entry_wizard.py:398): create the
    /// moves described by `move_data` and dispatch on the action.
    pub async fn do_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let move_vals = json_loads(&recs.get("move_data").await?)?;
        let items = move_vals.as_slice().unwrap_or(&[]).to_vec();
        // `self = self.with_context(skip_computed_taxes=True)`
        let recs = recs.with_context(vals! {"skip_computed_taxes": true});
        let action = recs.get("action").await?;
        if action == v!("change_period") {
            recs.call("_do_action_change_period", &[Value::from_vec(items)], &Object::new()).await
        } else if action == v!("change_account") {
            recs.call("_do_action_change_account", &[Value::from_vec(items)], &Object::new()).await
        } else {
            Ok(Ret::None)
        }
    }
}

method! {
    /// `_do_action_change_period(self, move_vals)` (account_automatic_entry_wizard.py:406):
    /// create and post the adjusting entries, reconcile the mirror lines and
    /// log the operation on the source moves.
    pub async fn _do_action_change_period(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_vals: Vec<Value> = p.get("move_vals", Vec::new())?;
        p.done()?;
        let move_vals = vals_list_of(move_vals);
        let accrual_account = if recs.get("account_type").await? == v!("income") {
            recs.recs("revenue_accrual_account").await?
        } else {
            recs.recs("expense_accrual_account").await?
        };

        let created_moves = recs.model("account.move").create(move_vals).await?;
        created_moves.call("_post", &[], &Object::new()).await?;

        let destination_move = created_moves.at(0)?;
        let mut destination_messages: Vec<String> = Vec::new();
        let mut accrual_move_messages: Vec<(String, Records, Vec<String>)> = Vec::new();

        // Reconcile lines that are exact mirrors of each other: same name,
        // same reconcilable account. `_get_move_dict_vals_change_period` names
        // each line after its source move (e.g. "Cut-off inv/001"), so
        // grouping by (name, account) naturally pairs each destination line
        // with its reversal
        let all_lines = unique_recs(&created_moves.recs("line_ids").await?).with_prefetch(None);
        let lines_to_reconcile = all_lines
            .filtered(|line| {
                let accrual_account = accrual_account.clone();
                Box::pin(async move {
                    let account = line.recs("account_id").await?;
                    let balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
                    let currency = line.recs("currency_id").await?;
                    Ok((account == accrual_account || account.get("reconcile").await?.is_truthy())
                        && !currency_is_zero(&currency, balance).await?)
                })
            })
            .await?
            .with_prefetch(None);
        // the grouping key `(line.name, line.account_id, line.partner_id,
        // line.currency_id, frozendict(line.analytic_distribution or {}))`
        let grouped = lines_to_reconcile
            .grouped(|line| {
                Box::pin(async move {
                    Ok(Value::from_vec([
                        line.get("name").await?,
                        m2o_id_value(&line.recs("account_id").await?),
                        m2o_id_value(&line.recs("partner_id").await?),
                        m2o_id_value(&line.recs("currency_id").await?),
                        py_or(&line.get("analytic_distribution").await?, &v!({})),
                    ]))
                })
            })
            .await?;
        // `list(lines_by_key.values())` — the plans travel as ids lists
        let plans: Vec<Value> =
            grouped.into_values().map(|(_key, lines)| rec_ids_value_of(&lines)).collect::<OdooResult<Vec<_>>>()?;
        recs.model("account.move.line")
            .with_context(vals! {"no_exchange_difference": true, "no_cash_basis": true})
            .call("_reconcile_plan", &[Value::from_vec(plans)], &Object::new())
            .await?;

        // `for move in self.move_line_ids.move_id:` — Python's `mapped` keeps
        // duplicates, so a move with several selected lines is visited once
        // per line
        let wizard_move_ids = recs.recs("move_line_ids").await?.mapped("move_id").await?;
        for move_id in &wizard_move_ids {
            let move_ = recs.model("account.move").browse(ids_of_value(move_id));
            let wizard_lines = recs.recs("move_line_ids").await?.origin();
            let move_lines = move_.recs("line_ids").await?;
            let mut amount = 0.0;
            for value in wizard_lines.intersect(&move_lines)?.mapped("balance").await? {
                amount += value.to_f64().ok_or_else(|| OdooError::internal("balance is not a float"))?;
            }
            let lock_safe_date = ret_value(
                recs.call("_get_lock_safe_date", &[move_.get("date").await?], &Object::new()).await?,
                "_get_lock_safe_date",
            )?;
            let expected_date = lock_safe_date.clone();
            let accrual_move = created_moves
                .slice(1, None)
                .filtered(|m| {
                    let expected_date = expected_date.clone();
                    Box::pin(async move { Ok(m.get("date").await?.py_eq(&expected_date)) })
                })
                .await?;
            // `self._format_strings(_("cancelling {percent}%% of {amount}"), move, amount)`
            let cancelling = ret_value(
                recs.call(
                    "_format_strings",
                    &[v!("cancelling {percent}%% of {amount}"), rec_ids_value_of(&move_)?, Value::from(amount)],
                    &Object::new(),
                )
                .await?,
                "_format_strings",
            )?
            .to_string();
            // `self._format_strings(_("postponing it to {new_date}"), move, amount)`
            let postponing = ret_value(
                recs.call(
                    "_format_strings",
                    &[v!("postponing it to {new_date}"), rec_ids_value_of(&move_)?, Value::from(amount)],
                    &Object::new(),
                )
                .await?,
                "_format_strings",
            )?
            .to_string();
            let body = percent_substitute(
                "%(title)s<ul><li>%(link1)s %(second)s</li><li>%(link2)s %(third)s</li></ul>",
                &[
                    ("title", html_escape_str("Adjusting Entries have been created for this invoice:")),
                    (
                        "link1",
                        ret_value(
                            recs.call("_format_move_link", &[rec_ids_value_of(&accrual_move)?], &Object::new()).await?,
                            "_format_move_link",
                        )?
                        .to_string(),
                    ),
                    ("second", html_escape_str(&cancelling)),
                    (
                        "link2",
                        ret_value(
                            recs.call("_format_move_link", &[rec_ids_value_of(&destination_move)?], &Object::new()).await?,
                            "_format_move_link",
                        )?
                        .to_string(),
                    ),
                    ("third", html_escape_str(&postponing)),
                ],
            )?;
            let mut kwargs = Object::new();
            kwargs.insert("body".to_string(), Value::from(body));
            move_.call("message_post", &[], &kwargs).await?;
            // `escape(_("Adjusting Entry {link} {percent}%% of {amount} recognized from {date}"))`
            destination_messages.push(
                ret_value(
                    recs
                        .call(
                            "_format_strings",
                            &[
                                v!("Adjusting Entry {link} {percent}%% of {amount} recognized from {date}"),
                                rec_ids_value_of(&move_)?,
                                Value::from(amount),
                            ],
                            &Object::new(),
                        )
                        .await?,
                    "_format_strings",
                )?
                .to_string(),
            );
            // `escape(_("Adjusting Entry {link} {percent}%% of {amount} recognized on {new_date}"))`
            let on_message = ret_value(
                recs
                    .call(
                        "_format_strings",
                        &[
                            v!("Adjusting Entry {link} {percent}%% of {amount} recognized on {new_date}"),
                            rec_ids_value_of(&move_)?,
                            Value::from(amount),
                        ],
                        &Object::new(),
                    )
                    .await?,
                "_format_strings",
            )?
            .to_string();
            let key = key_string(&rec_ids_value_of(&accrual_move)?);
            match accrual_move_messages.iter_mut().find(|(existing, _, _)| *existing == key) {
                Some((_, _, messages)) => messages.push(on_message),
                None => accrual_move_messages.push((key, accrual_move, vec![on_message])),
            }
        }

        // `Markup('<br/>\n').join(destination_messages)`
        let mut kwargs = Object::new();
        kwargs.insert("body".to_string(), Value::from(destination_messages.join("<br/>\n")));
        destination_move.call("message_post", &[], &kwargs).await?;
        for (_key, accrual_move, messages) in accrual_move_messages {
            let mut kwargs = Object::new();
            kwargs.insert("body".to_string(), Value::from(messages.join("<br/>\n")));
            accrual_move.call("message_post", &[], &kwargs).await?;
        }

        // open the generated entries
        let view_tree = recs
            .env()
            .ref_("account.view_move_tree", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID account.view_move_tree."))?;
        let mut action = Object::new();
        action.insert("name".to_string(), v!("Generated Entries"));
        action.insert(
            "domain".to_string(),
            v!([v!(["id", "in", Value::from_vec(ids_list_value_of(&created_moves))])]),
        );
        action.insert("res_model".to_string(), v!("account.move"));
        action.insert("view_mode".to_string(), v!("list,form"));
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        action.insert("views".to_string(), v!([v!([m2o_id_value(&view_tree), "list"]), v!([false, "form"])]));
        if created_moves.len() == 1 {
            action.insert("view_mode".to_string(), v!("form"));
            action.insert("res_id".to_string(), m2o_id_value(&created_moves));
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `_do_action_change_account(self, move_vals)` (account_automatic_entry_wizard.py:465):
    /// create and post the transfer entry, reconcile the lines and log the
    /// operation on the source moves.
    pub async fn _do_action_change_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_vals: Vec<Value> = p.get("move_vals", Vec::new())?;
        p.done()?;
        let move_vals = vals_list_of(move_vals);
        let destination = recs.recs("destination_account_id").await?;
        let new_move = recs.model("account.move").create(move_vals).await?;
        new_move.call("_post", &[], &Object::new()).await?;

        // Group lines
        let move_line_ids = recs.recs("move_line_ids").await?.with_prefetch(None);
        let destination_lines = move_line_ids
            .filtered(|line| {
                let destination = destination.clone();
                Box::pin(async move { Ok(line.recs("account_id").await? == destination) })
            })
            .await?
            .with_prefetch(None);
        let other_lines = move_line_ids.difference(&destination_lines)?.with_prefetch(None);
        let grouped = other_lines
            .grouped(|line| {
                Box::pin(async move {
                    Ok(Value::from_vec([
                        m2o_id_value(&line.recs("partner_id").await?),
                        m2o_id_value(&line.recs("currency_id").await?),
                        m2o_id_value(&line.recs("account_id").await?),
                    ]))
                })
            })
            .await?;

        // Reconcile
        for (_key, (key_value, lines)) in grouped {
            let key_items = key_value.as_slice().unwrap_or(&[]).to_vec();
            let partner_of = |item: &Value| recs.model("res.partner").browse(ids_of_value(item));
            let partner = partner_of(key_items.first().unwrap_or(&Value::Bool(false)));
            let currency = recs
                .model("res.currency")
                .browse(ids_of_value(key_items.get(1).unwrap_or(&Value::Bool(false))));
            let account = recs
                .model("account.account")
                .browse(ids_of_value(key_items.get(2).unwrap_or(&Value::Bool(false))));
            let new_move_lines = new_move.recs("line_ids").await?.with_prefetch(None);
            let partner_match = partner.clone();
            let currency_match = currency.clone();
            let account_match = account.clone();
            let matching = new_move_lines
                .filtered(|line| {
                    let partner = partner_match.clone();
                    let currency = currency_match.clone();
                    let account = account_match.clone();
                    Box::pin(async move {
                        Ok(line.recs("account_id").await? == account
                            && line.recs("partner_id").await? == partner
                            && line.recs("currency_id").await? == currency)
                    })
                })
                .await?;
            let to_reconcile = lines.concat_one(&matching)?;
            to_reconcile.call("reconcile", &[], &Object::new()).await?;

            if !destination_lines.is_empty() {
                let partner_match = partner.clone();
                let currency_match = currency.clone();
                let destination_match = destination.clone();
                let matching = new_move_lines
                    .filtered(|line| {
                        let partner = partner_match.clone();
                        let currency = currency_match.clone();
                        let destination = destination_match.clone();
                        Box::pin(async move {
                            Ok(line.recs("account_id").await? == destination
                                && line.recs("partner_id").await? == partner
                                && line.recs("currency_id").await? == currency)
                        })
                    })
                    .await?;
                let to_reconcile = destination_lines.concat_one(&matching)?;
                to_reconcile.call("reconcile", &[], &Object::new()).await?;
            }
        }

        // Log the operation on source moves. Python keys
        // `acc_transfer_per_move` by recordsets; the port keys it by ids.
        let mut acc_transfer_per_move: Vec<(String, Object)> = Vec::new();
        for line in move_line_ids.iter() {
            let move_id = m2o_id_value(&line.recs("move_id").await?);
            let account_id = m2o_id_value(&line.recs("account_id").await?);
            let balances = object_slot(&mut acc_transfer_per_move, &key_string(&move_id));
            let account_key = key_string(&account_id);
            let previous = balances.get(&account_key).and_then(Value::to_f64).unwrap_or(0.0);
            balances.insert(account_key, Value::from(previous + line.get("balance").await?.to_f64().unwrap_or(0.0)));
        }

        for (move_key, balances_per_account) in &acc_transfer_per_move {
            let move_ = record_of_key(recs, move_key, "account.move")?;
            let message_to_log = ret_opt_value(
                recs.call(
                    "_format_transfer_source_log",
                    &[Value::Object(balances_per_account.clone()), rec_ids_value_of(&new_move)?],
                    &Object::new(),
                )
                .await?,
                "_format_transfer_source_log",
            )?;
            if let Some(message) = message_to_log {
                let mut kwargs = Object::new();
                kwargs.insert("body".to_string(), message);
                move_.call("message_post", &[], &kwargs).await?;
            }
        }

        // Log on target move as well
        let serialized_moves: Object = acc_transfer_per_move
            .iter()
            .map(|(move_key, balances)| (move_key.clone(), Value::Object(balances.clone())))
            .collect();
        let body = ret_value(
            recs.call("_format_new_transfer_move_log", &[Value::Object(serialized_moves)], &Object::new()).await?,
            "_format_new_transfer_move_log",
        )?;
        let mut kwargs = Object::new();
        kwargs.insert("body".to_string(), body);
        new_move.call("message_post", &[], &kwargs).await?;

        let mut action = Object::new();
        action.insert("name".to_string(), v!("Transfer"));
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        action.insert("view_mode".to_string(), v!("form"));
        action.insert("res_model".to_string(), v!("account.move"));
        action.insert("res_id".to_string(), m2o_id_value(&new_move));
        Ok(Ret::Value(Value::Object(action)))
    }
}
