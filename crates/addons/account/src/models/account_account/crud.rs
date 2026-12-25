//! Port of `odoo/addons/account/models/account_account.py`: the CRUD,
//! onchange and action methods of `AccountAccount` — `default_get` (780-801),
//! the onchange family (910-939), `copy_data` (964-982), `name_create`
//! (1031-1041), `create` (1043-1085), `write` (1087-1110), `load`
//! (1112-1117), the default journals (1159-1179), `_load_records_write`
//! (1181-1185), the unlink guards (1187-1200) and the server actions
//! (1202-1288) (unit account-mdl-account_account).

use std::collections::{HashMap, HashSet};

use odoo::prelude::*;
use odoo_orm::fields::field_key;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

use super::compute::search_new_account_code_impl;
use crate::models::account_account::account_type_to_journal_type;

/// A command triple as a `Value` (`(code, id, values)`).
fn command_triple(code: odoo::value::Command, middle: i64, value: Value) -> Value {
    Value::Tuple(vec![Value::Int(code.code()), Value::Int(middle), value])
}

// ---------------------------------------------------------------------------
// `default_get` (account_account.py:780).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `default_get(self, fields)` (account_account.py:781): If we're creating
    /// a new account through a many2one, there are chances that we typed the
    /// account code instead of its name. In that case, switch both fields
    /// values.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        let mut context = Object::new();
        if fields.iter().any(|fname| fname == "name" || fname == "code") {
            let mut default_name = recs.env().context().get("default_name").cloned().unwrap_or(Value::Bool(false));
            let mut default_code = recs.env().context().get("default_code").cloned().unwrap_or(Value::Bool(false));
            if default_name.is_truthy() && !default_code.is_truthy() {
                // Python: with contextlib.suppress(ValueError): default_code = int(default_name)
                if let Some(text) = default_name.as_str() {
                    if let Ok(parsed) = text.trim().parse::<i64>() {
                        default_code = Value::Int(parsed);
                    }
                }
                if default_code.is_truthy() {
                    default_name = Value::Bool(false);
                }
                context.insert("default_name".to_string(), default_name);
                context.insert("default_code".to_string(), default_code);
            }
        }

        // Python: defaults = super(AccountAccount, self.with_context(**context)).default_get(fields)
        let recs_with_context = if context.is_empty() { recs.clone() } else { recs.with_context(context) };
        let ret = cx.call_super(&recs_with_context, args, kwargs).await?;
        let mut defaults = match ret {
            Ret::Value(Value::Object(defaults)) => defaults,
            Ret::Value(Value::Null) | Ret::None => Object::new(),
            _ => return Err(OdooError::internal("default_get did not return a dict")),
        };

        // Python: if 'code_mapping_ids' in fields and 'code_mapping_ids' not in defaults:
        //     defaults['code_mapping_ids'] = [Command.create({'company_id': c.id})
        //         for c in self.env.user.company_ids]
        if fields.iter().any(|fname| fname == "code_mapping_ids") && !defaults.contains_key("code_mapping_ids") {
            let user_companies = recs.env().user().recs("company_ids").await?;
            let mut commands = Vec::with_capacity(user_companies.len());
            for company in user_companies.iter() {
                let company_id = company.id()?.as_i64().unwrap_or_default();
                commands.push(command_triple(
                    odoo::value::Command::Create,
                    0,
                    v!({"company_id": company_id}),
                ));
            }
            defaults.insert("code_mapping_ids".to_string(), Value::from_vec(commands));
        }

        Ok(Ret::Value(Value::Object(defaults)))
    }
}

// ---------------------------------------------------------------------------
// The onchange family (account_account.py:910-939).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_onchange_account_type(self)` (account_account.py:911).
    pub async fn _onchange_account_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.get("account_type").await? == v!("off_balance") {
            recs.set("tax_ids", false).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_split_code_name(self, code_name)` (account_account.py:915): we only
    /// want to split the name on the first word if there is a digit in it.
    pub async fn _split_code_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code_name: Value = p.get("code_name", Value::Null)?;
        p.done()?;
        let _ = recs;
        // Python: code, name = ACCOUNT_REGEX.match(code_name or '').groups()
        let text = code_name.as_str().unwrap_or_default();
        let caps = super::ACCOUNT_REGEX
            .captures(text)
            .ok_or_else(|| OdooError::internal(format!("ACCOUNT_REGEX does not match {text:?}")))?;
        // Python's optional group holds None when it did not participate.
        let code = match caps.get(1) {
            Some(m) if !m.as_str().is_empty() => Value::from(m.as_str()),
            _ => Value::Null,
        };
        // Python: name.strip()
        let name = Value::from(caps.get(2).map(|m| m.as_str()).unwrap_or_default().trim());
        Ok(Ret::Value(v!([code, name])))
    }
}

odoo_orm::method! {
    /// `_onchange_name(self)` (account_account.py:921).
    pub async fn _onchange_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let name = recs.get("name").await?;
        let ret = recs.call("_split_code_name", &[name], &Object::new()).await?;
        let (code, name) = match ret {
            Ret::Value(Value::Array(items)) | Ret::Value(Value::Tuple(items)) if items.len() == 2 => {
                (items[0].clone(), items[1].clone())
            }
            _ => return Err(OdooError::internal("_split_code_name did not return a pair")),
        };
        if code.is_truthy() && !recs.get("code").await?.is_truthy() {
            recs.set("name", name).await?;
            recs.set("code", code).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_code(self)` (account_account.py:936): recompute the account
    /// type of the records that have no id or no type yet.
    pub async fn _onchange_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let to_update = recs
            .filtered(|account| {
                Box::pin(async move {
                    Ok(!account.id()?.is_truthy() || !account.get("account_type").await?.is_truthy())
                })
            })
            .await?;
        // Python: self.env.add_to_compute(self._fields['account_type'], to_update)
        recs.env().add_to_compute(&field_key(recs.model_name(), "account_type"), &to_update)?;
        to_update.modified(&["account_type"], false, false).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `copy_data` (account_account.py:964).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `copy_data(self, default=None)` (account_account.py:964): generate a
    /// new code per company for the copies.
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let default = default.unwrap_or_default();
        // Python: vals_list = super().copy_data(default)
        let ret = cx.call_super(recs, args, kwargs).await?;
        let rows = match ret {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("copy_data did not return a list of dicts")),
        };
        let mut vals_list: Vec<Object> = Vec::new();
        for row in rows.as_slice().unwrap_or_default() {
            // Python would raise a TypeError on None (the recursion marker)
            let vals = row
                .as_object()
                .ok_or_else(|| OdooError::internal("copy_data returned null for a record"))?;
            vals_list.push(vals.clone());
        }

        // Python: cache = defaultdict(set)
        let mut cache: HashMap<i64, HashSet<String>> = HashMap::new();
        for (account, vals) in recs.iter().zip(vals_list.iter_mut()) {
            let field = recs.class().get_field("company_ids")?;
            // Python: vals['company_ids'] — a KeyError when missing
            let company_ids_value = vals
                .get("company_ids")
                .cloned()
                .ok_or_else(|| OdooError::internal("KeyError: 'company_ids'"))?;
            let company_ids = field.convert_to_cache(&company_ids_value, &recs.browse(()), true).await?;
            let companies = recs.model("res.company").browse(
                company_ids.to_ids().unwrap_or_default().into_iter().map(Id::Db).collect::<Vec<_>>(),
            );

            if !default.contains_key("code_mapping_ids") && (!default.contains_key("code") || companies.len() > 1) {
                // Python: companies_to_get_new_account_codes = companies if
                //     'code' not in default else companies[1:]
                let companies_to_get_new_account_codes = if default.contains_key("code") {
                    companies.slice(1, None)
                } else {
                    companies.clone()
                };

                let mut code_mapping_ids: Vec<Value> = Vec::new();
                for company in companies_to_get_new_account_codes.iter() {
                    let company_id = company.id()?.as_i64().unwrap_or_default();
                    // Python: start_code = account.with_company(company).code
                    //     or account.with_company(account.company_ids[0]).code
                    let with_company = account.with_company(&company).await?;
                    let mut start_code = with_company.get("code").await?;
                    if !start_code.is_truthy() {
                        let first_company = account.recs("company_ids").await?.at(0)?;
                        start_code = account.with_company(&first_company).await?.get("code").await?;
                    }
                    let start_code = start_code.to_string();
                    // Python: new_code = account.with_company(company)
                    //     ._search_new_account_code(start_code, cache[company.id])
                    let codes = cache.entry(company_id).or_default();
                    let new_code = search_new_account_code_impl(&with_company, &start_code, codes).await?;
                    code_mapping_ids.push(command_triple(
                        odoo::value::Command::Create,
                        0,
                        v!({"company_id": company_id, "code": new_code.clone()}),
                    ));
                    codes.insert(new_code);
                }
                vals.insert("code_mapping_ids".to_string(), Value::from_vec(code_mapping_ids));
            }
        }

        let rows = vals_list.into_iter().map(Value::Object).collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}

// ---------------------------------------------------------------------------
// `name_create` (account_account.py:1031).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `name_create(self, name)` (account_account.py:1032): split the account
    /// name into account code and account name in import. When importing a
    /// file with accounts, the account code and name may be both entered in
    /// the name column. In this case, the name will be split into code and
    /// name.
    pub async fn name_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        if recs.env().context().contains_key("import_file") {
            let ret = recs.call("_split_code_name", &[v!(name)], &Object::new()).await?;
            let (code, name) = match ret {
                Ret::Value(Value::Array(items)) | Ret::Value(Value::Tuple(items)) if items.len() == 2 => {
                    (items[0].clone(), items[1].clone())
                }
                _ => return Err(OdooError::internal("_split_code_name did not return a pair")),
            };
            let records = recs.create(vec![vals! {"code": code, "name": name}]).await?;
            let record = records.at(0)?;
            let id = record.id()?.to_value();
            let display_name = record.get("display_name").await?;
            return Ok(Ret::Value(Value::from_vec([id, display_name])));
        }
        Err(OdooError::validation("Please create new accounts from the Chart of Accounts menu."))
    }
}

// ---------------------------------------------------------------------------
// `create` (account_account.py:1043).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `create(self, vals_list)` (account_account.py:1044): create the
    /// accounts, grouped by the companies they are shared with, and generate
    /// a code per company when a `prefix` is given.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list: Vec<Object> = match &vals_list_value {
            // backward compatibility: a single dict of values
            Value::Object(_) => vec![Object::from_value(&vals_list_value)?],
            _ => {
                let items = Vec::<Value>::from_value(&vals_list_value)?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in items {
                    vals_list.push(Object::from_value(&item)?);
                }
                vals_list
            }
        };

        let mut records_list: Vec<Records> = Vec::new();
        // Python: itertools.groupby(vals_list, lambda v: v.get('company_ids', [])) —
        // the consecutive runs sharing the same company_ids value.
        let mut index = 0usize;
        while index < vals_list.len() {
            let group_key = vals_list[index].get("company_ids").cloned().unwrap_or_else(Value::array);
            let mut end = index + 1;
            while end < vals_list.len()
                && vals_list[end]
                    .get("company_ids")
                    .cloned()
                    .unwrap_or_else(Value::array)
                    .py_eq(&group_key)
            {
                end += 1;
            }
            let vals_list_for_company: Vec<Object> = vals_list[index..end].to_vec();
            index = end;

            let mut group_vals: Vec<Object> = Vec::new();
            let mut cache: HashSet<String> = HashSet::new();

            // Determine the companies the new accounts will have.
            let field = recs.class().get_field("company_ids")?;
            let company_ids = field.convert_to_cache(&group_key, &recs.browse(()), true).await?;
            let mut companies = recs.model("res.company").browse(
                company_ids.to_ids().unwrap_or_default().into_iter().map(Id::Db).collect::<Vec<_>>(),
            );
            let current_company = recs.env().company().await?;
            if companies.contains(&current_company)? || companies.is_empty() {
                // The currently active company comes first.
                companies = current_company.union_one(&companies)?;
            }

            for mut vals in vals_list_for_company {
                if vals.contains_key("prefix") {
                    // Python: prefix = vals.pop('prefix') or ''
                    let prefix = vals
                        .shift_remove("prefix")
                        .filter(Value::is_truthy)
                        .and_then(|value| value.as_str().map(str::to_string))
                        .unwrap_or_default();
                    // Python: digits = vals.pop('code_digits') — a KeyError when missing
                    let digits = vals
                        .shift_remove("code_digits")
                        .and_then(|value| value.as_i64())
                        .ok_or_else(|| OdooError::internal("KeyError: 'code_digits'"))?;
                    // Python: start_code = prefix.ljust(digits - 1, '0') + '1'
                    //     if len(prefix) < digits else prefix
                    let start_code = if (prefix.len() as i64) < digits {
                        let width = (digits - 1).max(0) as usize;
                        format!("{:<0width$}1", prefix, width = width)
                    } else {
                        prefix
                    };
                    let with_company = recs.with_company(&companies.at(0)?).await?;
                    let code = search_new_account_code_impl(&with_company, &start_code, &cache).await?;
                    vals.insert("code".to_string(), v!(code.clone()));
                    cache.insert(code);
                }

                if !vals.contains_key("code") {
                    // prepopulate the code for precomputed fields depending on it
                    // Python: for mapping_command in vals.get('code_mapping_ids', []):
                    //     case Command.CREATE, _, {'company_id': company_id, 'code': code}
                    //         if company_id == companies[0].id
                    let first_company_id = companies.at(0)?.id()?.as_i64().unwrap_or_default();
                    if let Some(commands) = vals.get("code_mapping_ids").and_then(Value::as_slice) {
                        for command in commands {
                            let Some(parts) = command.as_slice() else { continue };
                            let is_create = parts.first().and_then(Value::as_i64)
                                == Some(odoo::value::Command::Create.code());
                            if !is_create {
                                continue;
                            }
                            let Some(values) = parts.get(2).and_then(Value::as_object) else { continue };
                            let company_id = values.get("company_id").and_then(Value::as_i64);
                            let code = values.get("code");
                            if company_id == Some(first_company_id) {
                                if let Some(code) = code.filter(|code| code.is_truthy()) {
                                    vals.insert("code".to_string(), code.clone());
                                    break;
                                }
                            }
                        }
                    }
                }

                group_vals.push(vals);
            }

            // Python: super(AccountAccount, self.with_context(...)).create(vals_list_for_company)
            let default_code_mapping_ids = recs
                .env()
                .context()
                .get("default_code_mapping_ids")
                .cloned()
                .unwrap_or_else(Value::array);
            let recs_with_context = recs.with_context(vals! {
                "allowed_company_ids": Value::from_vec(companies.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
                "defer_account_code_checks": true,
                "default_code_mapping_ids": default_code_mapping_ids,
            });
            let values = group_vals.into_iter().map(Value::Object).collect::<Vec<_>>();
            let ret = cx.call_super(&recs_with_context, &[Value::from_vec(values)], &Object::new()).await?;
            match ret {
                Ret::Records(new_accounts) => records_list.push(new_accounts),
                _ => return Err(OdooError::internal("create did not return records")),
            }
        }

        // Python: records = self.env['account.account'].union(records_list)
        let records = recs.model("account.account").union(records_list)?;
        records.call("_ensure_code_is_unique", &[], &Object::new()).await?;
        // Prevents infinite recursion when creating default accounts for journals
        if !recs.env().context().get("skip_auto_account_journal_creation").map_or(true, Value::is_truthy) {
            records.call("_create_default_journals", &[], &Object::new()).await?;
        }
        Ok(Ret::Records(records))
    }
}

// ---------------------------------------------------------------------------
// `write` (account_account.py:1087).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `write(self, vals)` (account_account.py:1088).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;

        if vals.contains_key("code_mapping_ids") && vals.contains_key("company_ids") {
            // Ensure `code_mapping_ids` is written before `company_ids` so we
            // don't trigger the `_ensure_code_is_unique` constraint when
            // writing multiple code mappings and multiple companies in the
            // same call to `write`.
            let code_mapping_ids = vals.shift_remove("code_mapping_ids").unwrap_or(Value::Null);
            recs.with_context(vals! {"defer_account_code_checks": true})
                .write(vals! {"code_mapping_ids": code_mapping_ids})
                .await?;
        }

        if vals.get("currency_id").is_some_and(Value::is_truthy) {
            let currency_id = vals.get("currency_id").cloned().unwrap_or(Value::Bool(false));
            for account in recs.iter() {
                let account_id = account.id()?.to_value();
                let domain = v!([
                    v!(["account_id", "=", account_id]),
                    v!(["currency_id", "not in", Value::Tuple(vec![Value::Bool(false), currency_id.clone()])]),
                ]);
                let count = recs.model("account.move.line").search_count(&domain, None).await?;
                if count > 0 {
                    return Err(OdooError::user(
                        "You cannot set a currency on this account as it already has some journal entries having a different foreign currency.",
                    ));
                }
            }
        }

        if vals.get("deprecated").is_some_and(Value::is_truthy) {
            let domain = v!([v!(["account_id", "in", Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())])]);
            let count = recs
                .model("account.tax.repartition.line")
                .search_count(&domain, Some(1))
                .await?;
            if count > 0 {
                return Err(OdooError::user(
                    "You cannot deprecate an account that is used in a tax distribution.",
                ));
            }
        }

        // Python: prefetch_fields=not any(field in vals for field in ['code', 'account_type'])
        let prefetch_fields = !vals.contains_key("code") && !vals.contains_key("account_type");
        let recs_with_context = recs.with_context(vals! {
            "defer_account_code_checks": true,
            "prefetch_fields": prefetch_fields,
        });
        let res = cx.call_super(&recs_with_context, &[Value::Object(vals.clone())], &Object::new()).await?;

        // Python: {'company_ids', 'code', 'code_mapping_ids'} & vals.keys()
        let touches_code = vals.contains_key("company_ids")
            || vals.contains_key("code")
            || vals.contains_key("code_mapping_ids");
        if !recs.env().context().get("defer_account_code_checks").map_or(false, Value::is_truthy) && touches_code {
            if vals.contains_key("company_ids") {
                // Because writing on the field without sudo won't update the
                // sudo cache (and vice versa) we need to invalidate so that
                // the sudo cache is up-to-date
                recs.invalidate_recordset(Some(&["company_ids"]), true).await?;
            }
            recs.call("_ensure_code_is_unique", &[], &Object::new()).await?;
        }

        Ok(res)
    }
}

// ---------------------------------------------------------------------------
// `load` (account_account.py:1112).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `load(self, fields, data)` (account_account.py:1113).
    pub async fn load(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        let data: Vec<Value> = p.get("data", Vec::new())?;
        p.done()?;
        // Python: super(AccountAccount, self.with_context(defer_account_code_checks=True)).load(...)
        let recs_with_context = recs.with_context(vals! {"defer_account_code_checks": true});
        let ret = cx
            .call_super(
                &recs_with_context,
                &[
                    Value::from_vec(fields.iter().map(|fname| Value::from(fname.as_str()))),
                    Value::from_vec(data),
                ],
                &Object::new(),
            )
            .await?;
        let load_data = match ret {
            Ret::Value(Value::Object(load_data)) => load_data,
            _ => return Err(OdooError::internal("load did not return a dict")),
        };

        // Python: {'company_ids', 'code', 'code_mapping_ids/code',
        //     'code_mapping_ids/company_id'} & set(fields)
        let touches_code = fields.iter().any(|fname| {
            matches!(
                fname.as_str(),
                "company_ids" | "code" | "code_mapping_ids/code" | "code_mapping_ids/company_id"
            )
        });
        if touches_code {
            let ids = load_data.get("ids").and_then(Value::to_ids).unwrap_or_default();
            let records = recs.browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>());
            records.call("_ensure_code_is_unique", &[], &Object::new()).await?;
        }
        Ok(Ret::Value(Value::Object(load_data)))
    }
}

// ---------------------------------------------------------------------------
// `_create_default_journals` (account_account.py:1159).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_create_default_journals(self)` (account_account.py:1160): create the
    /// account journals for the accounts that are of type 'asset_cash' or
    /// 'liability_credit_card'.
    pub async fn _create_default_journals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().context().get("chart_template_load").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }

        let accounts = recs
            .filtered(|account| {
                Box::pin(async move {
                    let account_type = account.get("account_type").await?.to_string();
                    Ok(account_type == "asset_cash" || account_type == "liability_credit_card")
                })
            })
            .await?;
        if accounts.is_empty() {
            return Ok(Ret::None);
        }

        let accounts_ids = Value::from_vec(accounts.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let journals = recs
            .model("account.journal")
            .search(&v!([v!(["default_account_id", "in", accounts_ids])]), 0, None, None)
            .await?;
        let accounts = accounts.difference(&journals.mapped_recs("default_account_id").await?)?;

        let mut vals_list = Vec::with_capacity(accounts.len());
        for account in accounts.iter() {
            let account_type = account.get("account_type").await?;
            // Python: ACCOUNT_TYPE_TO_JOURNAL_TYPE[account.account_type]
            let journal_type = account_type
                .as_str()
                .and_then(account_type_to_journal_type)
                .ok_or_else(|| OdooError::internal(format!("no journal type for account type {account_type}")))?;
            // Python: (account.company_ids[:1] or self.env.company).id
            let company = {
                let first = account.recs("company_ids").await?.slice(0, Some(1));
                if first.is_empty() {
                    recs.env().company().await?
                } else {
                    first.at(0)?
                }
            };
            let company_id = company.id()?.as_i64().unwrap_or_default();
            let account_id = account.id()?.as_i64().unwrap_or_default();
            let name = account.get("name").await?;
            vals_list.push(vals! {
                "name": name,
                "type": journal_type,
                "default_account_id": account_id,
                "company_id": company_id,
            });
        }
        recs.model("account.journal").create(vals_list).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_load_records_write` (account_account.py:1181).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_load_records_write(self, values)` (account_account.py:1182): the
    /// `prefix` / `code_digits` helper fields are consumed here.
    pub async fn _load_records_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut values: Object = p.get("values", Object::new())?;
        p.done()?;
        if values.contains_key("prefix") {
            // Python: del values['code_digits'] — a KeyError when missing
            values
                .shift_remove("code_digits")
                .ok_or_else(|| OdooError::internal("KeyError: 'code_digits'"))?;
            values
                .shift_remove("prefix")
                .ok_or_else(|| OdooError::internal("KeyError: 'prefix'"))?;
        }
        cx.call_super(recs, &[Value::Object(values)], &Object::new()).await
    }
}

// ---------------------------------------------------------------------------
// The unlink guards (account_account.py:1187-1200).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_unlink_except_contains_journal_items(self)` (account_account.py:1188).
    pub async fn _unlink_except_contains_journal_items(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = v!([v!(["account_id", "in", Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())])]);
        let count = recs.model("account.move.line").sudo(true).search_count(&domain, Some(1)).await?;
        if count > 0 {
            return Err(OdooError::user(
                "You cannot perform this action on an account that contains journal items.",
            ));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_unlink_except_linked_to_fiscal_position(self)` (account_account.py:1193).
    pub async fn _unlink_except_linked_to_fiscal_position(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ids = Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let domain = v!([
            v!("|"),
            v!(["account_src_id", "in", ids.clone()]),
            v!(["account_dest_id", "in", ids]),
        ]);
        let count = recs
            .model("account.fiscal.position.account")
            .search_count(&domain, Some(1))
            .await?;
        if count > 0 {
            let mut labels = Vec::with_capacity(recs.len());
            for account in recs.iter() {
                let code = account.get("code").await?;
                let name = account.get("name").await?;
                labels.push(format!("{code} - {}", name.to_string()));
            }
            return Err(OdooError::user(format!(
                "You cannot remove/deactivate the accounts \"{}\" which are set on the account mapping of a fiscal position.",
                labels.join(", "),
            )));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_unlink_except_linked_to_tax_repartition_line(self)` (account_account.py:1198).
    pub async fn _unlink_except_linked_to_tax_repartition_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = v!([v!(["account_id", "in", Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())])]);
        let count = recs
            .model("account.tax.repartition.line")
            .search_count(&domain, Some(1))
            .await?;
        if count > 0 {
            let mut labels = Vec::with_capacity(recs.len());
            for account in recs.iter() {
                let code = account.get("code").await?;
                let name = account.get("name").await?;
                labels.push(format!("{code} - {}", name.to_string()));
            }
            return Err(OdooError::user(format!(
                "You cannot remove/deactivate the accounts \"{}\" which are set on a tax repartition line.",
                labels.join(", "),
            )));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The server actions (account_account.py:1202-1288).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `action_open_related_taxes(self)` (account_account.py:1202).
    pub async fn action_open_related_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let record_id = recs.id()?.to_value();
        let related_taxes = recs
            .model("account.tax")
            .search(&v!([v!(["repartition_line_ids.account_id", "=", record_id])]), 0, None, None)
            .await?;
        let related_taxes_ids = Value::from_vec(related_taxes.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Taxes",
            "res_model": "account.tax",
            "views": v!([v!([false, "list"]), v!([false, "form"])]),
            "domain": v!([v!(["id", "in", related_taxes_ids])]),
        })))
    }
}

odoo_orm::method! {
    /// `action_validate_opening_move(self)` (account_account.py:1214).
    pub async fn action_validate_opening_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let opening_move = recs.env().company().await?.recs("account_opening_move_id").await?;
        if opening_move.is_empty() {
            return Err(OdooError::user("Even magicians can't post nothing!"));
        }

        opening_move.call("action_post", &[], &Object::new()).await?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Chart of Accounts",
            "res_model": "account.account",
            "view_mode": "list",
            "context": v!({"no_breadcrumbs": true}),
        })))
    }
}

odoo_orm::method! {
    /// `get_import_templates(self)` (account_account.py:1229).
    pub async fn get_import_templates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([v!({
            "label": "Template for Chart of Accounts",
            "template": "/account/static/xls/coa_import_template.xlsx",
        })])))
    }
}

odoo_orm::method! {
    /// `_merge_method(self, destination, source)` (account_account.py:1235):
    /// the accounts cannot be merged. The recordset parameters travel as ids
    /// through the call convention (contract §13).
    pub async fn _merge_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _destination: Value = p.get("destination", Value::Null)?;
        let _source: Value = p.get("source", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!({"error": "You cannot merge accounts."})))
    }
}

odoo_orm::method! {
    /// `action_unmerge(self)` (account_account.py:1240): split the account
    /// `self` into several accounts, one per company. The original account's
    /// codes are assigned respectively to the account created in each
    /// company.
    ///
    /// From an accounting perspective, this does not change anything to the
    /// journal items, since their account codes will remain unchanged.
    pub async fn action_unmerge(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;

        recs.call("_check_action_unmerge_possible", &[], &Object::new()).await?;
        recs.call("_action_unmerge_get_user_confirmation", &[], &Object::new()).await?;

        // Keep active company — Python replaces the whole context:
        // self.with_context({'allowed_company_ids': (self.env.company | self.env.user.company_ids).ids})
        let company = recs.env().company().await?;
        let user_companies = recs.env().user().recs("company_ids").await?;
        let companies = company.union_one(&user_companies)?;
        let accounts = recs.with_context(ContextReplace(vals! {
            "allowed_company_ids": Value::from_vec(companies.ids().iter().map(Id::to_value).collect::<Vec<_>>()),
        }));
        for account in accounts.iter() {
            // `_action_unmerge` is ported by unit account-mdl-account_account_2
            account.call("_action_unmerge", &[], &Object::new()).await?;
        }

        Ok(Ret::Value(v!({"type": "ir.actions.client", "tag": "soft_reload"})))
    }
}

odoo_orm::method! {
    /// `_check_action_unmerge_possible(self)` (account_account.py:1257):
    /// raises an error if the recordset `self` cannot be unmerged.
    pub async fn _check_action_unmerge_possible(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.check_access("write").await?;

        // Python: if forbidden_companies := (self.sudo().company_ids - self.env.user.company_ids)
        let user_companies = recs.env().user().recs("company_ids").await?;
        let forbidden_companies = recs.sudo(true).recs("company_ids").await?.difference(&user_companies)?;
        if !forbidden_companies.is_empty() {
            let mut names = Vec::with_capacity(forbidden_companies.len());
            for company in forbidden_companies.iter() {
                names.push(company.get("name").await?.to_string());
            }
            return Err(OdooError::user(format!(
                "You do not have the right to perform this operation as you do not have access to the following companies: {}.",
                names.join(", "),
            )));
        }
        for account in recs.iter() {
            if account.recs("company_ids").await?.len() == 1 {
                let display_name = account.get("display_name").await?;
                return Err(OdooError::user(format!(
                    "Account {display_name} cannot be unmerged as it already belongs to a single company. \
                     The unmerge operation only splits an account based on its companies.",
                )));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_action_unmerge_get_user_confirmation(self)` (account_account.py:1274):
    /// open a RedirectWarning asking the user whether to proceed with the
    /// merge.
    pub async fn _action_unmerge_get_user_confirmation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().context().get("account_unmerge_confirm").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }

        let mut msg = "Are you sure? This will perform the following operations:\n".to_string();
        let mut action = Value::Null;
        for account in recs.iter() {
            let display_name = account.get("display_name").await?;
            let companies = account.recs("company_ids").await?;
            msg.push_str(&format!(
                "Account {display_name} will be split in {}, one for each company:\n",
                companies.len(),
            ));
            for company in companies.iter() {
                let company_name = company.get("name").await?;
                let with_company = account.with_company(&company).await?;
                let account_display_name = with_company.get("display_name").await?;
                msg.push_str(&format!("    - {company_name}: {account_display_name}\n"));
            }
            // Python: self.env['ir.actions.actions']._for_xml_id('account.action_unmerge_accounts')
            let ret = recs
                .model("ir.actions.actions")
                .call("_for_xml_id", &[v!("account.action_unmerge_accounts")], &Object::new())
                .await?;
            action = super::ret_value(ret, "_for_xml_id")?;
        }
        // Python: additional_context={**self.env.context, 'account_unmerge_confirm': True}
        let mut additional_context = recs.env().context().clone();
        additional_context.insert("account_unmerge_confirm".to_string(), v!(true));
        Err(OdooError::RedirectWarning {
            message: msg,
            action,
            button_text: "Unmerge".to_string(),
            additional_context: Value::Object(additional_context),
        })
    }
}
