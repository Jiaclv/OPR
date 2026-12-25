//! Port of the CRUD side of `AccountJournal`
//! (`odoo/addons/account/models/account_journal.py` lines 734-1088): unlink,
//! copy_data, write, the alias helpers and the default-account creation.

use std::collections::HashMap;
use std::collections::HashSet;

use regex::Regex;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::safe_eval::const_eval;

use super::{env_ref, ids_of_value, into_recs, into_value, rec_ids_value_of};

method! {
    /// `unlink(self)` (account_journal.py:734).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut bank_accounts = recs.model("res.partner.bank");
        for bank_account in recs.mapped_recs("bank_account_id").await?.iter() {
            let bank_id = bank_account.id()?.to_value();
            let accounts = recs
                .search(&v!([v!(["bank_account_id", "=", bank_id])]), 0, None, None)
                .await?;
            // `accounts <= self`: every account of the search is in self
            let subset = accounts.ids().iter().all(|id| recs.ids().contains(id));
            if subset {
                bank_accounts = bank_accounts.concat_one(&bank_account)?;
            }
        }
        let journal_ids = Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<Value>>());
        recs.model("account.payment.method.line")
            .search(&v!([v!(["journal_id", "in", journal_ids])]), 0, None, None)
            .await?
            .unlink()
            .await?;
        // `super(AccountJournal, self).unlink()`
        let ret = cx.call_super(recs, args, kwargs).await?;
        bank_accounts.action_archive().await?;
        Ok(ret)
    }
}

method! {
    /// `copy_data(self, default=None)` (account_journal.py:745).
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        // `default = dict(default or {})` then `super().copy_data(default)`
        let default_value = Value::Object(default.unwrap_or_default());
        let vals_list = cx.call_super(recs, &[default_value], kwargs).await?;
        let mut vals_list: Vec<Object> = match vals_list {
            Ret::Value(Value::Array(rows)) => rows
                .into_iter()
                .map(|row| row.as_object().cloned().unwrap_or_default())
                .collect(),
            _ => Vec::new(),
        };

        // code_by_company_id: the codes of every journal of the companies of
        // the copies (a set per company)
        let journal_model = recs.model("account.journal").with_context(vals! {"active_test": false});
        let mut code_by_company_id: HashMap<String, HashSet<String>> = HashMap::new();
        for (company_key, group) in odoo_tools::misc::groupby(
            vals_list.clone(),
            |vals: &Object| vals
                .get("company_id")
                .map(|value| value.to_json().to_string())
                .unwrap_or_default(),
        ) {
            if code_by_company_id.contains_key(&company_key) {
                continue;
            }
            let company_value = group
                .first()
                .and_then(|vals| vals.get("company_id").cloned())
                .unwrap_or(Value::Bool(false));
            let company_domain = into_value(
                journal_model
                    .call("_check_company_domain", &[company_value.clone()], &Object::new())
                    .await?,
            );
            let rows = journal_model
                ._read_group(&company_domain, &[], &["code:array_agg".to_string()], &[], 0, None, None)
                .await?;
            // `..._read_group(...)[0][0]`
            let codes: HashSet<String> = rows
                .first()
                .and_then(Value::as_slice)
                .and_then(|row| row.first())
                .and_then(Value::as_slice)
                .map(|codes| codes.iter().map(Value::to_string).collect())
                .unwrap_or_default();
            code_by_company_id.insert(company_key, codes);
        }

        let digits_re = Regex::new(r"\d+").expect(r"\d+ compiles");
        for (_journal, vals) in recs.iter().zip(vals_list.iter_mut()) {
            // Find a unique code for the copied journal
            let company_key = vals
                .get("company_id")
                .cloned()
                .unwrap_or(Value::Bool(false))
                .to_json()
                .to_string();
            let Some(all_journal_codes) = code_by_company_id.get_mut(&company_key) else {
                continue;
            };

            let mut copy_code = vals
                .get("code")
                .cloned()
                .unwrap_or(Value::Bool(false))
                .to_string();
            let code_prefix = digits_re.replace_all(&copy_code, "").trim().to_string();
            let mut counter = 1;
            while counter <= all_journal_codes.len() && all_journal_codes.contains(&copy_code) {
                copy_code = format!("{code_prefix}{counter}");
                counter += 1;
            }
            if counter > all_journal_codes.len() {
                // Should never happen, but put there just in case.
                return Err(OdooError::user(
                    "Could not compute any code for the copy automatically. Please create it manually.",
                ));
            }
            all_journal_codes.insert(copy_code.clone());
            vals.insert("code".into(), Value::from(copy_code));
        }
        let rows: Vec<Value> = vals_list.into_iter().map(Value::Object).collect();
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}

method! {
    /// `write(self, vals)` (account_journal.py:776).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;

        // for journals, force a readable name instead of a sanitized name e.g. non ascii in journal names
        let alias_name = vals.get("alias_name").cloned().unwrap_or(Value::Bool(false));
        if alias_name.is_truthy() && !vals.contains_key("type") {
            let mail_alias = recs.model("mail.alias");
            // will raise if writing name on more than 1 record, using self[0] is safe
            let encodable = into_value(
                mail_alias
                    .call("_is_encodable", &[alias_name.clone()], &Object::new())
                    .await?,
            )
            .is_truthy();
            let sanitized = into_value(
                mail_alias
                    .call("_sanitize_alias_name", &[alias_name.clone()], &Object::new())
                    .await?,
            )
            .is_truthy();
            if !encodable || !sanitized {
                let fallback_name = recs.get("name").await?;
                let mut val_name = vals.get("name").cloned().unwrap_or_else(|| fallback_name.clone());
                if let Some(dict) = val_name.as_object() {
                    let lang = recs.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
                    val_name = dict
                        .get(&lang)
                        .cloned()
                        .unwrap_or_else(|| fallback_name.clone());
                }
                let first = recs.at(0)?;
                let first_company = first.recs("company_id").await?;
                let code = match vals.get("code") {
                    Some(code) => code.clone(),
                    None => recs.get("code").await?,
                };
                let new_alias = into_value(
                    recs
                        .call(
                            "_alias_prepare_alias_name",
                            &[
                                Value::Bool(false),
                                val_name,
                                code,
                                first.get("type").await?,
                                rec_ids_value_of(&first_company)?,
                            ],
                            &Object::new(),
                        )
                        .await?,
                );
                vals.insert("alias_name".into(), new_alias);
            }
        }

        for journal in recs.iter() {
            let mut company = journal.recs("company_id").await?;
            let vals_company_id = vals.get("company_id").cloned();
            if let Some(vals_company_id) = &vals_company_id {
                let journal_company = rec_ids_value_of(&company)?;
                if journal_company.py_eq(&Value::Bool(false)) || !journal_company.py_eq(vals_company_id) {
                    company = recs.model("res.company").browse(ids_of_value(vals_company_id));
                    let bank_account = journal.recs("bank_account_id").await?;
                    let bank_company = bank_account.recs("company_id").await?;
                    if !bank_company.is_empty() && bank_company != company {
                        let partner = company.recs("partner_id").await?;
                        bank_account
                            .call(
                                "write",
                                &[v!({
                                    "company_id": company.id()?.to_value(),
                                    "partner_id": rec_ids_value_of(&partner)?,
                                })],
                                &Object::new(),
                            )
                            .await?;
                    }
                }
            }
            if vals.contains_key("bank_account_id") {
                let bank_account_id = vals.get("bank_account_id").cloned().unwrap_or(Value::Bool(false));
                if bank_account_id.is_truthy() {
                    let bank_account = recs.model("res.partner.bank").browse(ids_of_value(&bank_account_id));
                    let holder = bank_account.recs("partner_id").await?;
                    let company_partner = company.recs("partner_id").await?;
                    if holder != company_partner {
                        return Err(OdooError::user(
                            "The partners of the journal's company and the related bank account mismatch.",
                        ));
                    }
                }
            }
            let restrict_mode = vals
                .get("restrict_mode_hash_table")
                .cloned()
                .unwrap_or(Value::Bool(false));
            if vals.contains_key("restrict_mode_hash_table") && !restrict_mode.is_truthy() {
                let journal_id = journal.id()?.to_value();
                let common_domain = v!([
                    v!(["journal_id", "=", journal_id]),
                    v!(["inalterable_hash", "!=", false]),
                ]);
                let domain = into_value(
                    recs
                        .model("account.move")
                        .call("_get_move_hash_domain", &[], &vals! {"common_domain": common_domain})
                        .await?,
                );
                let journal_entry = recs
                    .model("account.move")
                    .sudo(true)
                    .search_count(&domain, Some(1))
                    .await?;
                if journal_entry > 0 {
                    // `self._fields['restrict_mode_hash_table']
                    //  .get_description(self.env)['string']` — the port keeps
                    // the untranslated field label
                    let field_string = recs
                        .class()
                        .get_field("restrict_mode_hash_table")?
                        .string
                        .clone()
                        .unwrap_or_else(|| "restrict_mode_hash_table".to_string());
                    return Err(OdooError::user(format!(
                        "You cannot modify the field {field_string} of a journal that already has accounting entries.",
                    )));
                }
            }
        }

        // `result = super(AccountJournal, self).write(vals)`
        let result = cx
            .call_super(recs, &[Value::Object(vals.clone())], kwargs)
            .await?;

        // Ensure alias coherency when changing type
        let skip_alias_sync = recs
            .env()
            .context()
            .get("account_journal_skip_alias_sync")
            .map(Value::is_truthy)
            .unwrap_or(false);
        if vals.contains_key("type") && !skip_alias_sync {
            for journal in recs.iter() {
                let alias_vals = journal.call("_alias_get_creation_values", &[], &Object::new()).await?;
                let alias_vals = match alias_vals {
                    Ret::Value(Value::Object(alias_vals)) => alias_vals,
                    _ => Object::new(),
                };
                let mut update_vals = Object::new();
                if let Some(alias_defaults) = alias_vals.get("alias_defaults") {
                    update_vals.insert("alias_defaults".into(), alias_defaults.clone());
                }
                if let Some(alias_name) = alias_vals.get("alias_name") {
                    update_vals.insert("alias_name".into(), alias_name.clone());
                }
                journal.update(update_vals).await?;
            }
        }

        // Ensure the liquidity accounts are sharing the same foreign currency.
        if vals.contains_key("currency_id") {
            let bank_cash_credit = recs
                .filtered(|journal| {
                    Box::pin(async move {
                        let journal_type = journal.get("type").await?;
                        Ok(
                            journal_type == v!("bank") || journal_type == v!("cash") || journal_type == v!("credit"),
                        )
                    })
                })
                .await?;
            for journal in bank_cash_credit.iter() {
                let currency_id = journal.get("currency_id").await?;
                journal.recs("default_account_id").await?.set("currency_id", currency_id).await?;
            }
        }

        // Create the bank_account_id if necessary
        if vals.contains_key("bank_account_number") {
            let without_bank = recs
                .filtered(|journal| {
                    Box::pin(async move {
                        let journal_type = journal.get("type").await?;
                        let bank_account = journal.recs("bank_account_id").await?;
                        Ok(journal_type == v!("bank") && bank_account.is_empty())
                    })
                })
                .await?;
            for journal in without_bank.iter() {
                let number = vals.get("bank_account_number").cloned().unwrap_or(Value::Bool(false));
                let bic = vals.get("bank_bic").cloned().unwrap_or(Value::Bool(false));
                journal.call("set_bank_account", &[number, bic], &Object::new()).await?;
            }
        }
        if vals.contains_key("bank_account_number") || vals.contains_key("bank_account_id") {
            let banks = recs
                .filtered(|journal| {
                    Box::pin(async move { Ok(journal.get("type").await? == v!("bank")) })
                })
                .await?
                .recs("bank_account_id")
                .await?;
            for bank in banks.iter() {
                let trusted = into_value(bank.call("_user_can_trust", &[], &Object::new()).await?).is_truthy();
                if trusted {
                    bank.set("allow_out_payment", Value::Bool(true)).await?;
                }
            }
        }
        Ok(result)
    }
}

method! {
    /// `_alias_get_creation_values(self)` (account_journal.py:837).
    pub async fn _alias_get_creation_values(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let values = cx.call_super(recs, args, kwargs).await?;
        let mut values = match values {
            Ret::Value(Value::Object(values)) => values,
            _ => Object::new(),
        };

        let journal_type = recs.get("type").await?;
        let model_name = if journal_type == v!("bank") || journal_type == v!("cash") || journal_type == v!("credit") {
            "account.journal"
        } else {
            "account.move"
        };

        let alias_model_id = into_value(
            recs
                .model("ir.model")
                .call("_get_id", &[v!(model_name)], &Object::new())
                .await?,
        );
        values.insert("alias_model_id".into(), alias_model_id);

        // `if self.id:` — a new (unsaved) record reads as False in Python
        let self_id = recs.id().ok().filter(|id| matches!(id, Id::Db(id) if *id != 0));
        if let Some(self_id) = self_id {
            let name = recs.get("name").await?;
            let code = recs.get("code").await?;
            let company = recs.recs("company_id").await?;
            let alias_name = into_value(
                recs
                    .call(
                        "_alias_prepare_alias_name",
                        &[
                            recs.get("alias_name").await?,
                            name,
                            code,
                            journal_type.clone(),
                            rec_ids_value_of(&company)?,
                        ],
                        &Object::new(),
                    )
                    .await?,
            );
            values.insert("alias_name".into(), alias_name);
            // `literal_eval(self.alias_defaults or "{}")`
            let alias_defaults = recs.get("alias_defaults").await?;
            let alias_defaults = if alias_defaults.is_truthy() {
                alias_defaults.to_string()
            } else {
                "{}".to_string()
            };
            let defaults = const_eval(&alias_defaults)?;
            let mut defaults = defaults.as_object().cloned().unwrap_or_default();
            defaults.insert("company_id".into(), rec_ids_value_of(&company)?);
            let move_type = match journal_type.to_string().as_str() {
                "purchase" => "in_invoice",
                "sale" => "out_invoice",
                _ => "entry",
            };
            defaults.insert("move_type".into(), v!(move_type));
            defaults.insert("journal_id".into(), self_id.to_value());
            values.insert("alias_defaults".into(), Value::Object(defaults));
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `_alias_prepare_alias_name(self, alias_name, name, code, jtype, company)`
    /// (account_journal.py:858), `@api.model`: tool method generating standard
    /// journal alias, to ensure uniqueness and readability; reset for other
    /// journals than purchase / sale / bank / credit / cash.
    pub async fn _alias_prepare_alias_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let alias_name: Value = p.get("alias_name", Value::Bool(false))?;
        let name: Value = p.get("name", Value::Bool(false))?;
        let code: Value = p.get("code", Value::Bool(false))?;
        let jtype: String = p.get("jtype", String::new())?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        p.done()?;
        if !["purchase", "sale", "bank", "credit", "cash"].contains(&jtype.as_str()) {
            return Ok(Ret::Value(Value::Bool(false)));
        }

        // alias_name = next((string for string in (alias_name, name, code, jtype)
        //                    if (string and _is_encodable(string) and _sanitize_alias_name(string))), False)
        let mut selected = Value::Bool(false);
        for string in [alias_name, name, code, Value::from(jtype.as_str())] {
            if string.is_truthy() && alias_encodable(recs, &string).await? && alias_sanitize(recs, &string).await?.is_truthy() {
                selected = string;
                break;
            }
        }
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let main_company = env_ref(recs, "base.main_company").await?;
        if company != main_company {
            let company_name = company.get("name").await?;
            let company_identifier = if alias_encodable(recs, &company_name).await? {
                alias_sanitize(recs, &company_name).await?
            } else {
                company.id()?.to_value()
            };
            // Python: `f'-{company_identifier}' not in alias_name` — the type
            // check above guarantees a string in practice
            let selected_str = selected.as_str().unwrap_or_default().to_string();
            if !selected_str.contains(&format!("-{}", company_identifier.to_string())) {
                selected = Value::from(format!(
                    "{}-{}",
                    selected_str,
                    company_identifier.to_string()
                ));
            }
        }
        Ok(Ret::Value(alias_sanitize(recs, &selected).await?))
    }
}

method! {
    /// `_ensure_unique_alias(self, vals, company)` (account_journal.py:878),
    /// `@api.model`: check uniqueness of the alias name within the given alias
    /// domain. :param vals: the values of the journal. :return: a unique alias
    /// name.
    pub async fn _ensure_unique_alias(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        p.done()?;
        let alias_name = vals.get("alias_name").cloned().unwrap_or(Value::Bool(false));
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let alias_domain = company.recs("alias_domain_id").await?;
        let alias_domain_name = if alias_domain.is_empty() {
            Value::Bool(false)
        } else {
            alias_domain.get("name").await?
        };

        let mut domain = vec![v!(["alias_name", "=", alias_name.clone()])];
        if alias_domain_name.is_truthy() {
            domain.push(v!("|"));
            domain.push(v!(["alias_domain", "=", alias_domain_name]));
            domain.push(v!(["alias_domain_id", "=", false]));
        }

        let existing_alias = recs
            .model("mail.alias")
            .search_count(&Value::from_vec(domain), Some(1))
            .await?;

        let alias_name = if existing_alias > 0 {
            let code = vals.get("code").cloned().unwrap_or(Value::Bool(false));
            Value::from(format!("{}-{}", alias_name.to_string(), code.to_string()))
        } else {
            alias_name
        };

        Ok(Ret::Value(alias_sanitize(recs, &alias_name).await?))
    }
}

method! {
    /// `_get_next_journal_default_code(self, journal_type, company, cache=None,
    /// protected_codes=False)` (account_journal.py:898), `@api.model`.
    pub async fn _get_next_journal_default_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let journal_type: String = p.get("journal_type", String::new())?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let cache: Value = p.get("cache", Value::Bool(false))?;
        let protected_codes: Value = p.get("protected_codes", Value::Bool(false))?;
        p.done()?;
        let prefix_map = v!({
            "sale": "INV",
            "purchase": "BILL",
            "cash": "CSH",
            "bank": "BNK",
            "credit": "CCD",
            "general": "MISC",
        });
        let journal_code_base = match prefix_map.get(&journal_type) {
            Some(base) => base.clone(),
            // Python: `None + '%'` raises TypeError
            None => {
                return Err(OdooError::internal(format!(
                    "unsupported operand type(s) for +: 'NoneType' and 'str' (journal type {journal_type:?})"
                )));
            }
        };
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let company_domain = into_value(
            recs
                .model("account.journal")
                .call("_check_company_domain", &[rec_ids_value_of(&company)?], &Object::new())
                .await?,
        );
        let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        domain_items.push(v!(["code", "=like", Value::from(format!("{}%", journal_code_base.to_string()))]));
        let journals = recs
            .model("account.journal")
            .with_context(vals! {"active_test": false})
            .search(&Value::from_vec(domain_items), 0, None, None)
            .await?;
        let mut existing_codes: HashSet<String> = journals
            .mapped("code")
            .await?
            .iter()
            .map(Value::to_string)
            .collect();
        // `+ (cache or [])`
        if let Some(cached) = cache.as_slice().filter(|_| cache.is_truthy()) {
            existing_codes.extend(cached.iter().map(Value::to_string));
        }

        for num in 1..100 {
            // journal_code has a maximal size of 5, hence we can enforce the boundary num < 100
            let journal_code = format!("{}{}", journal_code_base.to_string(), num);
            // (protected_codes and journal_code not in protected_codes or not protected_codes)
            let not_protected = if protected_codes.is_truthy() {
                let protected: Vec<String> = protected_codes
                    .as_slice()
                    .map(|items| items.iter().map(Value::to_string).collect())
                    .unwrap_or_default();
                !protected.contains(&journal_code)
            } else {
                true
            };
            if !existing_codes.contains(&journal_code) && not_protected {
                return Ok(Ret::Value(Value::from(journal_code)));
            }
        }
        // Python returns None when the loop exhausts
        Ok(Ret::Value(Value::Null))
    }
}

method! {
    /// `_prepare_liquidity_account_vals(self, company, code, vals)`
    /// (account_journal.py:920), `@api.model`.
    pub async fn _prepare_liquidity_account_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (company_id, code, vals) = prepare_account_vals_params(recs, args, kwargs).await?;
        Ok(Ret::Value(v!({
            "name": vals.get("name").cloned().unwrap_or(Value::Null),
            "code": code,
            "parent_id": vals.get("parent_id").cloned().unwrap_or(Value::Null),
            "account_type": "asset_cash",
            "currency_id": vals.get("currency_id").cloned().unwrap_or(Value::Null),
            "company_ids": v!([v!([4, company_id, 0])]), // [Command.link(company.id)]
        })))
    }
}

method! {
    /// `_prepare_credit_account_vals(self, company, code, vals)`
    /// (account_journal.py:931), `@api.model`.
    pub async fn _prepare_credit_account_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let (company_id, code, vals) = prepare_account_vals_params(recs, args, kwargs).await?;
        Ok(Ret::Value(v!({
            "name": vals.get("name").cloned().unwrap_or(Value::Null),
            "code": code,
            "parent_id": vals.get("parent_id").cloned().unwrap_or(Value::Null),
            "account_type": "liability_credit_card",
            "currency_id": vals.get("currency_id").cloned().unwrap_or(Value::Null),
            "company_ids": v!([v!([4, company_id, 0])]), // [Command.link(company.id)]
        })))
    }
}

/// The common parameters of `_prepare_{liquidity,credit}_account_vals`.
async fn prepare_account_vals_params(
    recs: &Records,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<(Value, Value, Object)> {
    let mut p = Params::new(args, kwargs);
    let company_value: Value = p.get("company", Value::Bool(false))?;
    let code: Value = p.get("code", Value::Bool(false))?;
    let vals: Object = p.get("vals", Object::new())?;
    p.done()?;
    let company = recs.model("res.company").browse(ids_of_value(&company_value));
    Ok((company.id()?.to_value(), code, vals))
}

method! {
    /// `_create_default_account(self, company, journal_type, vals)`
    /// (account_journal.py:942), `@api.model`.
    pub async fn _create_default_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let journal_type: String = p.get("journal_type", String::new())?;
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_value));
        let company_ids = rec_ids_value_of(&company)?;

        // Don't get the digits on 'chart_template' since the chart template could be a custom one.
        let account_model = recs.model("account.account").with_company(&company).await?;
        let company_domain = into_value(
            recs
                .model("account.account")
                .call("_check_company_domain", &[company_ids.clone()], &Object::new())
                .await?,
        );
        let random_account = account_model.search(&company_domain, 0, Some(1), Some("id")).await?;
        let digits = if random_account.is_empty() {
            6
        } else {
            // `len(random_account.code or '')`
            let code = random_account.get("code").await?;
            code.as_str().unwrap_or_default().chars().count()
        };

        let account_prefix = if journal_type == "bank" || journal_type == "credit" {
            optional_str(&company, "bank_account_code_prefix").await?
        } else if journal_type == "cash" {
            let cash_prefix = optional_str(&company, "cash_account_code_prefix").await?;
            if cash_prefix.is_empty() {
                optional_str(&company, "bank_account_code_prefix").await?
            } else {
                cash_prefix
            }
        } else {
            String::new()
        };

        let parent_id = into_value(
            recs
                .model("account.chart.template")
                .with_company(&company)
                .await?
                .call("_get_account_parent_id", &[v!(account_prefix.as_str())], &Object::new())
                .await?,
        );
        let mut account_vals = vals.clone();
        account_vals.insert("parent_id".into(), parent_id);
        // `account_prefix.ljust(digits, '0')`
        let mut start_code = account_prefix.clone();
        while start_code.chars().count() < digits {
            start_code.push('0');
        }
        let default_account_code = into_value(
            account_model
                .call("_search_new_account_code", &[v!(start_code)], &Object::new())
                .await?,
        );

        let default_account_vals = if journal_type == "bank" || journal_type == "cash" {
            into_value(
                recs
                    .call(
                        "_prepare_liquidity_account_vals",
                        &[company_ids.clone(), default_account_code.clone(), Value::Object(account_vals)],
                        &Object::new(),
                    )
                    .await?,
            )
            .as_object()
            .cloned()
            .unwrap_or_default()
        } else if journal_type == "credit" {
            into_value(
                recs
                    .call(
                        "_prepare_credit_account_vals",
                        &[company_ids, default_account_code.clone(), Value::Object(account_vals)],
                        &Object::new(),
                    )
                    .await?,
            )
            .as_object()
            .cloned()
            .unwrap_or_default()
        } else {
            Object::new()
        };

        let account_model = recs.model("account.account");
        let default_account = into_recs(
            account_model
                .with_context(vals! {"skip_auto_account_journal_creation": true})
                .call("create", &[Value::Object(default_account_vals)], &Object::new())
                .await?,
            &account_model,
        )?;
        if !default_account.is_empty() {
            let account_id = default_account.id()?;
            let company_id = company.id()?;
            // self.env['ir.model.data']._update_xmlids([...]) — the recordset
            // travels as its id (contract §14)
            let record_ids = rec_ids_value_of(&default_account)?;
            let xml_id = format!(
                "account.{}_{}_journal_default_account_{}",
                company_id.as_i64().unwrap_or(0),
                journal_type,
                account_id.as_i64().unwrap_or(0),
            );
            recs.model("ir.model.data")
                .call(
                    "_update_xmlids",
                    &[v!([v!({
                        "xml_id": xml_id,
                        "record": record_ids,
                        "noupdate": true,
                    })])],
                    &Object::new(),
                )
                .await?;
        }
        // `return default_account.id`
        Ok(Ret::Value(
            default_account.ids().first().map(Id::to_value).unwrap_or(Value::Null),
        ))
    }
}

/// The `Option<&str>` of a related many2one field of ``recs`` (`''` for the
/// falsy values).
async fn optional_str(recs: &Records, fname: &str) -> OdooResult<String> {
    let value = if recs.is_empty() {
        Value::Bool(false)
    } else {
        recs.get(fname).await?
    };
    Ok(if value.is_truthy() {
        value.to_string()
    } else {
        String::new()
    })
}

method! {
    /// `_check_company_domain(self, companies)` (account_journal.py:48): the
    /// class attribute assignment `_check_company_domain =
    /// models.check_company_domain_parent_of`.
    pub async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        let domain = odoo_orm::models_company::check_company_domain_parent_of(recs, &companies).await?;
        Ok(Ret::Value(domain))
    }
}

/// `self.env['mail.alias']._is_encodable(string)`.
async fn alias_encodable(recs: &Records, string: &Value) -> OdooResult<bool> {
    Ok(into_value(
        recs
            .model("mail.alias")
            .call("_is_encodable", &[string.clone()], &Object::new())
            .await?,
    )
    .is_truthy())
}

/// `self.env['mail.alias']._sanitize_alias_name(string)`.
async fn alias_sanitize(recs: &Records, string: &Value) -> OdooResult<Value> {
    Ok(into_value(
        recs
            .model("mail.alias")
            .call("_sanitize_alias_name", &[string.clone()], &Object::new())
            .await?,
    ))
}

method! {
    /// `_fill_missing_values(self, vals, protected_codes=False)` (account_journal.py:984),
    /// `@api.model`. Deviation: Python mutates ``vals`` in place; through a
    /// dynamic call the filled dict comes back instead (see
    /// [`fill_missing_values_impl`]).
    pub async fn _fill_missing_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        let protected_codes: Value = p.get("protected_codes", Value::Bool(false))?;
        p.done()?;
        fill_missing_values_impl(recs, &mut vals, &protected_codes).await?;
        Ok(Ret::Value(Value::Object(vals)))
    }
}

/// The body of `_fill_missing_values` (account_journal.py:984-1056), mutating
/// ``vals`` like Python does.
async fn fill_missing_values_impl(recs: &Records, vals: &mut Object, protected_codes: &Value) -> OdooResult<()> {
    let journal_type = vals.get("type").cloned().unwrap_or(Value::Bool(false));
    let is_import = recs.env().context().contains_key("import_file");
    let mut journal_type = journal_type;
    if is_import && !journal_type.is_truthy() {
        vals.insert("type".into(), v!("general"));
        journal_type = v!("general");
    }

    // 'type' field is required.
    if !journal_type.is_truthy() {
        return Ok(());
    }

    // === Fill missing company ===
    let company = match vals.get("company_id").filter(|value| value.is_truthy()) {
        Some(company_id) => recs.model("res.company").browse(ids_of_value(company_id)),
        None => recs.env().company().await?,
    };
    vals.insert("company_id".into(), company.id()?.to_value());
    let company_ids = rec_ids_value_of(&company)?;

    if journal_type == v!("bank") || journal_type == v!("cash") {
        let has_liquidity_accounts = vals
            .get("default_account_id")
            .cloned()
            .unwrap_or(Value::Bool(false));
        let has_profit_account = vals
            .get("profit_account_id")
            .cloned()
            .unwrap_or(Value::Bool(false));
        let has_loss_account = vals.get("loss_account_id").cloned().unwrap_or(Value::Bool(false));

        // === Fill missing name ===
        // vals['name'] = vals.get('name') or vals.get('bank_account_number') or vals.get('name_placeholder')
        let mut name = vals.get("name").cloned().unwrap_or(Value::Bool(false));
        if !name.is_truthy() {
            name = vals
                .get("bank_account_number")
                .cloned()
                .unwrap_or(Value::Bool(false));
        }
        if !name.is_truthy() {
            name = vals
                .get("name_placeholder")
                .cloned()
                .unwrap_or(Value::Bool(false));
        }
        vals.insert("name".into(), name);

        // === Fill missing accounts ===
        if !has_liquidity_accounts.is_truthy() {
            let account_id = into_value(
                recs
                    .with_context(vals! {"skip_auto_account_journal_creation": true})
                    .call(
                        "_create_default_account",
                        &[company_ids.clone(), journal_type.clone(), Value::Object(vals.clone())],
                        &Object::new(),
                    )
                    .await?,
            );
            vals.insert("default_account_id".into(), account_id);
        }
        if (journal_type == v!("cash") || journal_type == v!("bank")) && !has_profit_account.is_truthy() {
            let profit_account = company.recs("default_cash_difference_income_account_id").await?;
            vals.insert(
                "profit_account_id".into(),
                profit_account.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false)),
            );
        }
        if (journal_type == v!("cash") || journal_type == v!("bank")) && !has_loss_account.is_truthy() {
            let loss_account = company.recs("default_cash_difference_expense_account_id").await?;
            vals.insert(
                "loss_account_id".into(),
                loss_account.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false)),
            );
        }
    } else if journal_type == v!("purchase") {
        // if account := ProductCategory._fields['property_account_expense_categ_id']
        //     .get_company_dependent_fallback(ProductCategory):
        //     vals.setdefault('default_account_id', account.id)
        let class = recs.env().registry().get_model("product.category")?;
        let field = class.get_field("property_account_expense_categ_id")?;
        let account = field
            .get_company_dependent_fallback(&recs.model("product.category"))
            .await?;
        if account.is_truthy() {
            vals.entry("default_account_id".to_string()).or_insert(account);
        }
    } else if journal_type == v!("sale") {
        // if account := ProductCategory._fields['property_account_income_categ_id']
        //     .get_company_dependent_fallback(ProductCategory):
        //     vals.setdefault('default_account_id', account.id)
        let class = recs.env().registry().get_model("product.category")?;
        let field = class.get_field("property_account_income_categ_id")?;
        let account = field
            .get_company_dependent_fallback(&recs.model("product.category"))
            .await?;
        if account.is_truthy() {
            vals.entry("default_account_id".to_string()).or_insert(account);
        }
    }

    if journal_type == v!("credit") {
        let has_default_account = vals
            .get("default_account_id")
            .map(|value| value.is_truthy())
            .unwrap_or(false);
        if !has_default_account {
            let account_model = recs.model("account.account").with_company(&company).await?;
            let company_domain = into_value(
                recs
                    .model("account.account")
                    .call("_check_company_domain", &[company_ids.clone()], &Object::new())
                    .await?,
            );
            let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            domain_items.push(v!(["account_type", "=", "liability_credit_card"]));
            let found = account_model
                .search(&Value::from_vec(domain_items), 0, Some(1), None)
                .await?;
            let mut default_account_id = found
                .ids()
                .first()
                .map(Id::to_value)
                .unwrap_or(Value::Bool(false));
            if !default_account_id.is_truthy() {
                default_account_id = into_value(
                    recs
                        .with_context(vals! {"skip_auto_account_journal_creation": true})
                        .call(
                            "_create_default_account",
                            &[company_ids.clone(), journal_type.clone(), Value::Object(vals.clone())],
                            &Object::new(),
                        )
                        .await?,
                );
            }
            vals.insert("default_account_id".into(), default_account_id);
        }
    }

    if is_import && !vals.get("code").map(Value::is_truthy).unwrap_or(false) {
        let name_value = vals.get("name").cloned().unwrap_or(Value::Bool(false));
        // code, name = self.env['account.account']._split_code_name(vals['name'])
        let split = into_value(
            recs
                .model("account.account")
                .call("_split_code_name", &[name_value.clone()], &Object::new())
                .await?,
        );
        let (mut code, name) = match split.as_slice() {
            Some(parts) if parts.len() == 2 => (parts[0].clone(), parts[1].clone()),
            _ => (Value::Bool(false), name_value.clone()),
        };
        if code.is_truthy() && name.is_truthy() {
            vals.insert("name".into(), name);
        } else {
            code = name_value.clone();
        }
        // vals['code'] = code if not protected_codes or code not in protected_codes
        //                else self._get_next_journal_default_code(journal_type, company,
        //                                                         protected_codes)
        // (Python passes the protected codes as the ``cache`` positional)
        let protected_list: Vec<String> = protected_codes
            .as_slice()
            .map(|items| items.iter().map(Value::to_string).collect())
            .unwrap_or_default();
        let new_code = if !protected_codes.is_truthy() || !protected_list.contains(&code.to_string()) {
            code.clone()
        } else {
            into_value(
                recs
                    .call(
                        "_get_next_journal_default_code",
                        &[journal_type.clone(), company_ids.clone(), protected_codes.clone()],
                        &Object::new(),
                    )
                    .await?,
            )
        };
        vals.insert("code".into(), new_code.clone());
        if !new_code.is_truthy() {
            return Err(OdooError::user(format!(
                "Cannot generate an unused journal code. Please change the name for journal {}.",
                name_value.to_string(),
            )));
        }
    }

    // === Fill missing alias name for sale / purchase / bank / credit / cash, to force alias creation ===
    let journal_type_str = journal_type.to_string();
    if ["sale", "purchase", "bank", "credit", "cash"].contains(&journal_type_str.as_str()) {
        if !vals.contains_key("alias_name") {
            let mut val_name = vals.get("name").cloned().unwrap_or_else(|| v!(""));
            if let Some(dict) = val_name.as_object() {
                let lang = recs.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
                val_name = dict.get(&lang).cloned().filter(|value| value.is_truthy()).unwrap_or(v!(""));
            }
            let alias_name = into_value(
                recs
                    .call(
                        "_alias_prepare_alias_name",
                        &[
                            Value::Bool(false),
                            val_name,
                            vals.get("code").cloned().unwrap_or(Value::Bool(false)),
                            journal_type.clone(),
                            company_ids.clone(),
                        ],
                        &Object::new(),
                    )
                    .await?,
            );
            vals.insert("alias_name".into(), alias_name);
        }
        let alias_name = into_value(
            recs
                .call(
                    "_ensure_unique_alias",
                    &[Value::Object(vals.clone()), company_ids.clone()],
                    &Object::new(),
                )
                .await?,
        );
        vals.insert("alias_name".into(), alias_name);
    }

    if !vals.get("name").map(Value::is_truthy).unwrap_or(false)
        && vals.get("name_placeholder").map(Value::is_truthy).unwrap_or(false)
    {
        let placeholder = vals.get("name_placeholder").cloned().unwrap_or(Value::Bool(false));
        vals.insert("name".into(), placeholder);
    }
    Ok(())
}

method! {
    /// `create(self, vals_list)` (account_journal.py:1058), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list: Vec<Object> = match &vals_list_value {
            // backward compatibility: `vals_list` may be a dictionary
            Value::Object(_) => vec![Object::from_value(&vals_list_value)?],
            _ => {
                let items = Vec::<Value>::from_value(&vals_list_value)?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in &items {
                    vals_list.push(Object::from_value(item)?);
                }
                vals_list
            }
        };
        // have to keep track of new journal codes when importing
        let codes = if recs.env().context().contains_key("import_file") {
            let codes: Vec<Value> = vals_list
                .iter()
                .filter_map(|vals| vals.get("code").cloned())
                .collect();
            Value::from_vec(codes)
        } else {
            Value::Bool(false)
        };
        for vals in &mut vals_list {
            fill_missing_values_impl(recs, vals, &codes).await?;
        }

        // journals = super(AccountJournal, self.with_context(mail_create_nolog=True)).create(vals_list)
        let args_values: Vec<Value> = vals_list.iter().map(|vals| Value::Object(vals.clone())).collect();
        let created = cx
            .call_super(
                &recs.with_context(vals! {"mail_create_nolog": true}),
                &[Value::from_vec(args_values)],
                kwargs,
            )
            .await?;
        let journals = into_recs(created, recs)?;

        for (journal, vals) in journals.iter().zip(vals_list.iter()) {
            // Create the bank_account_id if necessary
            if journal.get("type").await? == v!("bank") {
                let bank_account = journal.recs("bank_account_id").await?;
                if bank_account.is_empty() {
                    let number = vals
                        .get("bank_account_number")
                        .cloned()
                        .unwrap_or(Value::Bool(false));
                    if number.is_truthy() {
                        let bic = vals.get("bank_bic").cloned().unwrap_or(Value::Bool(false));
                        journal.call("set_bank_account", &[number, bic], &Object::new()).await?;
                    }
                }
                let bank_account = journal.recs("bank_account_id").await?;
                if !bank_account.is_empty() {
                    let trusted = into_value(bank_account.call("_user_can_trust", &[], &Object::new()).await?)
                        .is_truthy();
                    if trusted {
                        bank_account.set("allow_out_payment", Value::Bool(true)).await?;
                    }
                }
            }
        }

        Ok(Ret::Records(journals))
    }
}

method! {
    /// `set_bank_account(self, account_number, bank_bic=None)` (account_journal.py:1077):
    /// create a res.partner.bank (if not exists) and set it as value of the
    /// field bank_account_id.
    pub async fn set_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let account_number: Value = p.get("account_number", Value::Bool(false))?;
        let bank_bic: Value = p.get("bank_bic", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let company = recs.recs("company_id").await?;
        let partner = company.recs("partner_id").await?;
        let bank_model = recs.model("res.partner.bank");
        let bank_account = bank_model
            .call(
                "_find_or_create_bank_account",
                &[],
                &vals! {
                    "account_number": account_number,
                    "partner": rec_ids_value_of(&partner)?,
                    "allow_company_account_creation": true,
                    "company": rec_ids_value_of(&company)?,
                    // Python carries the recordset of self in the extra values;
                    // recordsets travel through dynamic calls as ids
                    "extra_create_vals": vals! {
                        "bank_bic": bank_bic,
                        "journal_id": recs.id()?.to_value(),
                    },
                },
            )
            .await?;
        let bank_account = into_recs(bank_account, &bank_model)?;
        recs.set(
            "bank_account_id",
            bank_account.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false)),
        )
        .await?;
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::addon::ModelDef;
    use odoo_orm::fields::FieldDef;
    use std::sync::Arc as StdArc;

    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::super::model::AccountJournal;

    /// An `account.journal` class with this unit's methods, plus a
    /// `res.company`, in a null-cursor environment (every statement succeeds,
    /// queries return no rows — so the search finds no existing code).
    async fn journal_recs() -> Records {
        let mut registry = Registry::init("account_journal_crud", Vec::new());
        let mut class = ModelClass::new("account.journal", ModelMeta::new("account.journal"));
        class.fields.insert("id".into(), defined("account.journal", FieldDef::id()));
        for fname in ["name", "code"] {
            class.fields.insert(
                fname.into(),
                defined("account.journal", FieldDef::char(fname).store(true)),
            );
        }
        class
            .fields
            .insert("active".into(), defined("account.journal", FieldDef::boolean("active")));
        for method in AccountJournal.methods() {
            class.methods.insert(
                method.name.to_string(),
                StdArc::new(MethodChain::from_methods(vec![method])),
            );
        }
        // a `_check_company_domain` stub standing before the real one: the
        // test exercises the code selection, not the company domain (whose
        // SQL expansion would need the comodel machinery)
        class.methods.insert(
            "_check_company_domain".to_string(),
            StdArc::new(MethodChain::from_methods(vec![
                Method::new("_check_company_domain", test_check_company_domain_empty),
                Method::new("_check_company_domain", _check_company_domain),
            ])),
        );
        registry.set_model("account.journal", StdArc::new(class));
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company
            .fields
            .insert("name".into(), defined("res.company", FieldDef::char("name")));
        company.fields.insert(
            "parent_path".into(),
            defined("res.company", FieldDef::char("parent_path")),
        );
        registry.set_model("res.company", StdArc::new(company));
        register_empty_ir_default(&mut registry);
        let env = Environment::null_cursor(StdArc::new(registry));
        env.model("account.journal")
    }

    odoo_orm::method! {
        /// The `_check_company_domain` stub of the fixture: an empty domain
        /// (every record matches).
        async fn test_check_company_domain_empty(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!([])))
        }
    }

    async fn call_value(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.unwrap() {
            odoo_orm::method::Ret::Value(value) => value,
            other => panic!("expected a value from {method}, got {other:?}"),
        }
    }

    #[test]
    fn test_get_next_journal_default_code() {
        block_on(async {
            let recs = journal_recs().await;
            // no existing code: the first candidate of the prefix map wins
            let code = call_value(
                &recs,
                "_get_next_journal_default_code",
                &[v!("sale"), v!(1), Value::Bool(false), Value::Bool(false)],
            )
            .await;
            assert_eq!(code.as_str(), Some("INV1"));

            let code = call_value(
                &recs,
                "_get_next_journal_default_code",
                &[v!("purchase"), v!(1), Value::Bool(false), Value::Bool(false)],
            )
            .await;
            assert_eq!(code.as_str(), Some("BILL1"));
        });
    }

    #[test]
    fn test_get_next_journal_default_code_skips_the_cache_and_protected_codes() {
        block_on(async {
            let recs = journal_recs().await;
            // the codes of the cache are taken
            let code = call_value(
                &recs,
                "_get_next_journal_default_code",
                &[v!("bank"), v!(1), v!(["BNK1", "BNK2"]), Value::Bool(false)],
            )
            .await;
            assert_eq!(code.as_str(), Some("BNK3"));

            // an unknown journal type raises like the Python `None + '%'`
            let result = recs
                .call(
                    "_get_next_journal_default_code",
                    &[v!("unknown"), v!(1), Value::Bool(false), Value::Bool(false)],
                    &Object::new(),
                )
                .await;
            assert!(result.is_err());
        });
    }

    /// A field of ``model`` with the attributes the registry composition
    /// computes ([`FieldDef::setup_attrs`]).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// An `ir.default` model whose `_get_model_defaults` returns an empty dict
    /// (the base addon is not ported; the defaults then come from the
    /// context and the field defaults only).
    fn register_empty_ir_default(registry: &mut Registry) {
        odoo_orm::method! {
            async fn _get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Value(Value::Object(Object::new())))
            }
        }
        let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        ir_default.methods.insert(
            "_get_model_defaults".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", _get_model_defaults)])),
        );
        registry.set_model("ir.default", StdArc::new(ir_default));
    }

    /// A minimal `block_on` for the async tests: the futures never await real
    /// I/O, so a poll loop with a no-op waker is enough.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        use std::task::{Context, Poll, Wake, Waker};

        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: StdArc<Self>) {}
        }
        let waker = Waker::from(StdArc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        let mut fut = Box::pin(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }
}
