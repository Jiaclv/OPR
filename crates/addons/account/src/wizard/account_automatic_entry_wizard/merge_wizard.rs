//! Port of `odoo/addons/account/wizard/account_merge_wizard.py` (unit
//! account-wiz-account_automatic_entry_wizard): the methods of
//! `AccountMergeWizard` (`account.merge.wizard`) and
//! `AccountMergeWizardLine` (`account.merge.wizard.line`).
//!
//! The Python dicts keyed by recordsets (`account_belonging_to_company`) are
//! keyed by the record id; the grouping keys (Python tuples) are keyed by the
//! canonical JSON string of the key value (`key_string` of the unit root) —
//! the `grouping_key` field carries that string, which the Python replaces by
//! `str(tuple)` (an identity token only, see the status file).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::fields::field_key;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::SQL;

use super::{
    call_recs, command_clear, command_create, command_set, ids_list_value_of, ids_of_value, json_dumps,
    key_string, m2o_id_value, py_and, rec_ids_value_of, ret_value,
};

// ---------------------------------------------------------------------------
// `AccountMergeWizard`.
// ---------------------------------------------------------------------------

method! {
    /// `default_get(self, fields)` (account_merge_wizard.py:28),
    /// `@api.model` — extends 'base'.
    pub async fn merge_default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?
            .ok_or_else(|| OdooError::internal("default_get() missing 1 required positional argument: 'fields'"))?;
        p.done()?;
        let mut res = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
            Ret::None => Object::new(),
            _ => return Err(OdooError::internal("default_get did not return a dict")),
        };
        // `if not set(fields) & {'account_ids', 'wizard_line_ids'} or
        //  set(res.keys()) & {'account_ids', 'wizard_line_ids'}`
        let asked = fields.iter().any(|name| name == "account_ids" || name == "wizard_line_ids");
        let preset = res.keys().any(|name| name == "account_ids" || name == "wizard_line_ids");
        if !asked || preset {
            return Ok(Ret::Value(Value::Object(res)));
        }

        if recs.env().context().get("active_model").map(Value::to_string).as_deref() != Some("account.account") {
            return Err(OdooError::user("This can only be used on accounts."));
        }
        // `len(self.env.context.get('active_ids') or []) < 2`
        let active_ids = recs.env().context().get("active_ids").cloned().unwrap_or_else(|| v!([]));
        if active_ids.as_slice().unwrap_or(&[]).len() < 2 {
            return Err(OdooError::user("You must select at least 2 accounts."));
        }

        // `res['account_ids'] = [Command.set(self.env.context.get('active_ids'))]`
        let ids: Vec<i64> = active_ids.as_slice().unwrap_or(&[]).iter().filter_map(Value::to_i64).collect();
        res.insert("account_ids".to_string(), Value::from_vec([command_set(ids)]));
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_get_grouping_key(self, account)` (account_merge_wizard.py:41): return
    /// a grouping key for the given account (the Python tuple; the port
    /// carries it as an array of the values).
    pub async fn _get_grouping_key(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let account_ids: Value = p.get("account", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let account = recs.model("account.account").browse(ids_of_value(&account_ids));
        let mut grouping_fields = vec!["account_type", "non_trade", "currency_id", "reconcile", "active"];
        if recs.get("is_group_by_name").await?.is_truthy() {
            grouping_fields.push("name");
        }
        let mut key: Vec<Value> = Vec::with_capacity(grouping_fields.len());
        for field in grouping_fields {
            key.push(account.get(field).await?);
        }
        Ok(Ret::Value(Value::from_vec(key)))
    }
}

method! {
    /// `_compute_wizard_line_ids(self)` (account_merge_wizard.py:50),
    /// `@api.depends('is_group_by_name', 'account_ids')` — determine which
    /// accounts to merge together.
    pub async fn _compute_wizard_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            // Filter out Bank / Cash accounts
            let accounts = wizard
                .recs("account_ids")
                .await?
                .origin()
                .filtered(|a| {
                    Box::pin(async move {
                        let account_type = a.get("account_type").await?;
                        Ok(account_type != v!("asset_bank") && account_type != v!("asset_cash"))
                    })
                })
                .await?
                .with_prefetch(None);

            let mut wizard_lines_vals_list: Vec<Object> = Vec::new();
            let mut sequence = 0i64;
            let grouped = accounts
                .grouped(|account| {
                    let wizard = wizard.clone();
                    Box::pin(async move {
                        ret_value(
                            wizard.call("_get_grouping_key", &[rec_ids_value_of(&account)?], &Object::new()).await?,
                            "_get_grouping_key",
                        )
                    })
                })
                .await?;
            for (_key, (grouping_key, group_accounts)) in grouped {
                // `str(grouping_key)` — the identity token the `grouping_key`
                // field carries (the canonical JSON of the key values)
                let grouping_key_str = key_string(&grouping_key);
                sequence += 1;
                let mut section = Object::new();
                section.insert("display_type".to_string(), v!("line_section"));
                section.insert("grouping_key".to_string(), Value::from(grouping_key_str.clone()));
                section.insert("sequence".to_string(), Value::from(sequence));
                section.insert("account_id".to_string(), m2o_id_value(&group_accounts.at(0)?)); // Used to compute the group name
                wizard_lines_vals_list.push(section);
                for account in group_accounts.iter() {
                    sequence += 1;
                    let mut line = Object::new();
                    line.insert("display_type".to_string(), v!("account"));
                    line.insert("account_id".to_string(), m2o_id_value(&account));
                    line.insert("grouping_key".to_string(), Value::from(grouping_key_str.clone()));
                    line.insert("is_selected".to_string(), v!(true));
                    line.insert("sequence".to_string(), Value::from(sequence));
                    wizard_lines_vals_list.push(line);
                }
            }

            let commands: Vec<Value> = std::iter::once(command_clear())
                .chain(wizard_lines_vals_list.into_iter().map(command_create))
                .collect();
            wizard.set("wizard_line_ids", Value::from_vec(commands)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_disable_merge_button(self)` (account_merge_wizard.py:81),
    /// `@api.depends('wizard_line_ids.is_selected', 'wizard_line_ids.info')`.
    pub async fn _compute_disable_merge_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let lines = wizard.recs("wizard_line_ids").await?.with_prefetch(None);
            let lines_to_merge = lines
                .filtered(|l| {
                    Box::pin(async move {
                        Ok(l.get("display_type").await? == v!("account")
                            && l.get("is_selected").await?.is_truthy()
                            && !l.get("info").await?.is_truthy())
                    })
                })
                .await?;
            let grouped = lines_to_merge.grouped_field("grouping_key").await?;
            let disable = grouped.into_values().all(|(_key, group)| group.len() < 2);
            wizard.set("disable_merge_button", Value::from(disable)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_window_action(self)` (account_merge_wizard.py:89).
    pub async fn _get_window_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let view = recs
            .env()
            .ref_("account.account_merge_wizard_form", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID account.account_merge_wizard_form."))?;
        let mut action = Object::new();
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        action.insert("name".to_string(), v!("Merge Accounts"));
        action.insert("view_id".to_string(), m2o_id_value(&view));
        action.insert("context".to_string(), Value::Object(recs.env().context().clone()));
        action.insert("res_model".to_string(), v!("account.merge.wizard"));
        action.insert("res_id".to_string(), recs.id()?.to_value());
        action.insert("target".to_string(), v!("new"));
        action.insert("view_mode".to_string(), v!("form"));
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `action_merge(self)` (account_merge_wizard.py:102): merge each group of
    /// accounts in `self.wizard_line_ids`.
    pub async fn action_merge(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account_ids = recs.recs("account_ids").await?;
        recs.call("_check_access_rights", &[rec_ids_value_of(&account_ids)?], &Object::new()).await?;

        for wizard in recs.iter() {
            let lines = wizard.recs("wizard_line_ids").await?.with_prefetch(None);
            let lines_selected = lines
                .filtered(|l| {
                    Box::pin(async move {
                        Ok(l.get("display_type").await? == v!("account")
                            && l.get("is_selected").await?.is_truthy()
                            && !l.get("info").await?.is_truthy())
                    })
                })
                .await?;
            let grouped = lines_selected.grouped_field("grouping_key").await?;
            for (_key, (_value, group)) in grouped {
                if group.len() > 1 {
                    // This ensures that if one account in the group has hashed
                    // entries, it appears first, ensuring that its ID doesn't
                    // get changed by the merge.
                    let accounts = group
                        .sorted(Some("account_has_hashed_entries"), true)
                        .await?
                        .recs("account_id")
                        .await?;
                    recs.call("_action_merge", &[rec_ids_value_of(&accounts)?], &Object::new()).await?;
                }
            }
        }

        let mut params = Object::new();
        params.insert("type".to_string(), v!("success"));
        params.insert("sticky".to_string(), v!(false));
        params.insert("message".to_string(), v!("Accounts successfully merged!"));
        params.insert("next".to_string(), v!({"type": "ir.actions.act_window_close"}));
        let mut action = Object::new();
        action.insert("type".to_string(), v!("ir.actions.client"));
        action.insert("tag".to_string(), v!("display_notification"));
        action.insert("params".to_string(), Value::Object(params));
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `_check_access_rights(self, accounts)` (account_merge_wizard.py:126),
    /// `@api.model`.
    pub async fn _check_access_rights(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let accounts_ids: Value = p.get("accounts", Value::Bool(false))?;
        p.done()?;
        let accounts = recs.model("account.account").browse(ids_of_value(&accounts_ids));
        accounts.check_access("write").await?;
        // `accounts.sudo().company_ids - self.env.user.company_ids`
        let forbidden = accounts
            .sudo(true)
            .recs("company_ids")
            .await?
            .difference(&recs.env().user().recs("company_ids").await?)?;
        if !forbidden.is_empty() {
            let mut names: Vec<String> = Vec::new();
            for company in forbidden.iter() {
                names.push(company.get("name").await?.to_string());
            }
            return Err(OdooError::user(format!(
                "You do not have the right to perform this operation as you do not have access to the following companies: {}.",
                names.join(", ")
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_action_merge(self, accounts)` (account_merge_wizard.py:135),
    /// `@api.model` — merge `accounts`:
    /// - the first account is extended to each company of the others, keeping
    ///   their codes and names;
    /// - the others are deleted; and
    /// - journal items and other references are retargeted to the first
    ///   account.
    pub async fn _action_merge(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let accounts_ids: Value = p.get("accounts", Value::Bool(false))?;
        p.done()?;
        let accounts = recs.model("account.account").browse(ids_of_value(&accounts_ids));

        // Step 1: Keep track of the company_ids and codes we should write on
        // the account. We will do so only at the end, to avoid triggering the
        // constraint that prevents duplicate codes.
        let company_ids_to_write = accounts.sudo(true).recs("company_ids").await?;
        // Python: `SQL(..., to_flush=accounts._fields['code_store'])` — the
        // query depends on the field, so it is flushed first
        accounts.flush_model(Some(&["code_store"])).await?;
        let mut params = Object::new();
        params.insert("account_ids".to_string(), Value::Tuple(ids_list_value_of(&accounts)));
        let sql = SQL::format_named(
            "SELECT jsonb_object_agg(key, value)
              FROM account_account, jsonb_each_text(account_account.code_store)
             WHERE account_account.id IN %(account_ids)s",
            &params,
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        // `)[0][0]` — Python raises IndexError on an empty result
        let code_by_company = rows
            .into_iter()
            .next()
            .and_then(|row| row.into_iter().next())
            .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;

        let account_to_merge_into = accounts.at(0)?;
        let accounts_to_remove = accounts.slice(1, None);

        // Step 2: Check that we have write access to all the accounts and
        // access to all the companies of these accounts.
        recs.call("_check_access_rights", &[accounts_ids], &Object::new()).await?;

        // Step 3: Update records in DB.
        // 3.1: Update foreign keys in DB. The parent path must be rebuilt
        let children_to_move = recs
            .model("account.account")
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .search(
                &v!([v!(["parent_id", "in", Value::from_vec(ids_list_value_of(&accounts_to_remove))])]),
                0,
                None,
                None,
            )
            .await?;
        let wizard_model = recs.model("base.partner.merge.automatic.wizard");
        let wiz = call_recs(
            wizard_model.call("new", &[], &Object::new()).await?,
            &wizard_model,
        );
        wiz.call(
            "_update_foreign_keys_generic",
            &[v!("account.account"), rec_ids_value_of(&accounts_to_remove)?, rec_ids_value_of(&account_to_merge_into)?],
            &Object::new(),
        )
        .await?;
        children_to_move.invalidate_recordset(Some(&["parent_id"]), false).await?;
        children_to_move._parent_store_update().await?;

        // 3.2: Update Reference and Many2OneReference fields that reference
        // account.account
        wiz.call(
            "_update_reference_fields_generic",
            &[v!("account.account"), rec_ids_value_of(&accounts_to_remove)?, rec_ids_value_of(&account_to_merge_into)?],
            &Object::new(),
        )
        .await?;

        // 3.3: Merge translations
        let mut params = Object::new();
        params.insert("account_ids".to_string(), Value::Tuple(ids_list_value_of(&accounts)));
        let sql = SQL::format_named(
            "SELECT id, name
               FROM account_account
              WHERE id IN %(account_ids)s",
            &params,
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        let mut account_name_by_id: Object = Object::new();
        for row in rows {
            let id = row.first().and_then(Value::as_i64).unwrap_or(0);
            account_name_by_id.insert(id.to_string(), row.get(1).cloned().unwrap_or(Value::Bool(false)));
        }

        // Construct JSON of name translations, with first account taking
        // precedence
        let mut merged_account_name = Object::new();
        for id in accounts.ids().iter().rev() {
            let db_id = id
                .as_i64()
                .ok_or_else(|| OdooError::internal("the accounts to merge are not saved"))?;
            let name = account_name_by_id
                .get(&db_id.to_string())
                .ok_or_else(|| OdooError::internal(format!("KeyError: {db_id}")))?;
            if let Some(name_object) = name.as_object() {
                for (lang, text) in name_object {
                    merged_account_name.insert(lang.clone(), text.clone());
                }
            }
        }

        let mut params = Object::new();
        params.insert("account_name_json".to_string(), Value::from(json_dumps(&Value::Object(merged_account_name))?));
        params.insert("account_to_merge_into_id".to_string(), m2o_id_value(&account_to_merge_into));
        recs
            .env()
            .cr()
            .execute_named(
                "UPDATE account_account
                    SET name = %(account_name_json)s
                  WHERE id = %(account_to_merge_into_id)s",
                &params,
            )
            .await?;

        // Step 4: Remove merged accounts
        recs.env().invalidate_all(true).await?;
        let mut params = Object::new();
        params.insert("account_ids_to_delete".to_string(), Value::Tuple(ids_list_value_of(&accounts_to_remove)));
        recs
            .env()
            .cr()
            .execute_named(
                "DELETE FROM account_account
                  WHERE id IN %(account_ids_to_delete)s",
                &params,
            )
            .await?;

        // Clear ir.model.data ormcache
        recs.env().transaction().invalidate_ormcache("default");

        // Step 5: Write company_ids and codes on the account
        let mut params = Object::new();
        // `code_by_company and json.dumps(code_by_company)`
        params.insert(
            "code_by_company_json".to_string(),
            py_and(&code_by_company, &Value::from(json_dumps(&code_by_company)?)),
        );
        params.insert("account_to_merge_into_id".to_string(), m2o_id_value(&account_to_merge_into));
        recs
            .env()
            .cr()
            .execute_named(
                "UPDATE account_account
                   SET code_store = %(code_by_company_json)s
                 WHERE id = %(account_to_merge_into_id)s",
                &params,
            )
            .await?;

        account_to_merge_into
            .sudo(true)
            .set("company_ids", Value::from_vec(ids_list_value_of(&company_ids_to_write)))
            .await?;
        recs.env().add_to_compute(&field_key("account.account", "tag_ids"), &account_to_merge_into)?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `AccountMergeWizardLine`.
// ---------------------------------------------------------------------------

method! {
    /// `_compute_account_has_hashed_entries(self)` (account_merge_wizard.py:268),
    /// `@api.depends('account_id')` — optimization to avoid having to re-check
    /// which accounts have hashed entries.
    pub async fn _compute_account_has_hashed_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let account_union = recs.recs("account_id").await?.with_prefetch(None);
        let domain = v!([
            v!(["account_id", "in", Value::from_vec(ids_list_value_of(&account_union))]),
            v!(["move_id.inalterable_hash", "!=", false]),
        ]);
        let query = recs
            .model("account.move.line")
            ._search(&odoo_orm::domains::Domain::new(&domain)?, 0, None, None, true, true)
            .await?;
        let sql = query.select(&[SQL::new("DISTINCT account_move_line.account_id")?])?;
        let rows = recs.env().execute_query(&sql).await?;
        let hashed: HashSet<i64> = rows.iter().filter_map(|row| row.first().and_then(Value::as_i64)).collect();
        let lines_with_hashed_entries = recs
            .filtered(|line| {
                let hashed = hashed.clone();
                Box::pin(async move {
                    Ok(line
                        .recs("account_id")
                        .await?
                        .id()?
                        .as_i64()
                        .is_some_and(|id| hashed.contains(&id)))
                })
            })
            .await?;
        lines_with_hashed_entries.set("account_has_hashed_entries", Value::Bool(true)).await?;
        recs.difference(&lines_with_hashed_entries)?
            .set("account_has_hashed_entries", Value::Bool(false))
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_info(self)` (account_merge_wizard.py:281),
    /// `@api.depends('account_id', 'wizard_id.wizard_line_ids.is_selected',
    /// 'display_type')` — this re-computes the error message for each wizard
    /// line every time the user selects or deselects a wizard line.
    ///
    /// In reality accounts will only affect the mergeability of other
    /// accounts in the same merge group. Therefore this method delegates the
    /// logic of determining whether an account can be merged to
    /// `_apply_different_companies_constraint` and
    /// `_apply_hashed_moves_constraint` which work on a merge group basis.
    pub async fn _compute_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let sections = recs
            .filtered(|l| Box::pin(async move { Ok(l.get("display_type").await? == v!("line_section")) }))
            .await?;
        for wizard_line in sections.iter() {
            let info = ret_value(wizard_line.call("_get_group_name", &[], &Object::new()).await?, "_get_group_name")?;
            wizard_line.set("info", info).await?;
        }
        let account_lines = recs
            .filtered(|l| Box::pin(async move { Ok(l.get("display_type").await? == v!("account")) }))
            .await?
            .with_prefetch(None);
        // `grouped(lambda l: (l.wizard_id, l.grouping_key))`
        let grouped = account_lines
            .grouped(|l| {
                Box::pin(async move {
                    Ok(Value::from_vec([m2o_id_value(&l.recs("wizard_id").await?), l.get("grouping_key").await?]))
                })
            })
            .await?;
        for (_key, (_value, group)) in grouped {
            // Reset the error messages for the wizard lines in the group to
            // False, then re-compute them for the whole group.
            group.set("info", Value::Bool(false)).await?;
            group.call("_apply_different_companies_constraint", &[], &Object::new()).await?;
            group.call("_apply_hashed_moves_constraint", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_group_name(self)` (account_merge_wizard.py:297): return a
    /// human-readable name for a wizard line's group, based on its
    /// `account_id`, in the format:
    /// '{Trade/Non-trade} Receivable {USD} {Reconcilable} {Deprecated}'
    pub async fn _get_group_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let account = recs.recs("account_id").await?;
        let wizard = recs.recs("wizard_id").await?;
        // `dict(self.pool['account.account'].account_type._description_selection(self.env))
        //  [self.account_id.account_type]`
        let class = recs.env().registry().get_model("account.account")?;
        let field = class.get_field("account_type")?;
        let selection = odoo_orm::fields_selection::selection_description_selection(field, recs).await?;
        let account_type = account.get("account_type").await?;
        let mut account_type_label = selection
            .iter()
            .find(|(key, _)| Value::from(key.as_str()).py_eq(&account_type))
            .map(|(_, label)| label.clone())
            .ok_or_else(|| OdooError::internal(format!("KeyError: {account_type:?}")))?;
        if account_type == v!("asset_receivable") || account_type == v!("liability_payable") {
            account_type_label = if account.get("non_trade").await?.is_truthy() {
                format!("Non-trade {account_type_label}")
            } else {
                format!("Trade {account_type_label}")
            };
        }

        let mut other_name_elements: Vec<String> = Vec::new();
        let currency = account.recs("currency_id").await?;
        if !currency.is_empty() {
            other_name_elements.push(currency.get("name").await?.to_string());
        }
        if account.get("reconcile").await?.is_truthy() {
            other_name_elements.push("Reconcilable".to_string());
        }
        if !account.get("active").await?.is_truthy() {
            other_name_elements.push("Deprecated".to_string());
        }

        let grouping_key_name = if !wizard.get("is_group_by_name").await?.is_truthy() {
            if other_name_elements.is_empty() {
                account_type_label
            } else {
                format!("{} ({})", account_type_label, other_name_elements.join(", "))
            }
        } else {
            let mut elements = vec![account_type_label];
            elements.extend(other_name_elements);
            format!("{} ({})", account.get("name").await?.to_string(), elements.join(", "))
        };
        Ok(Ret::Value(Value::from(grouping_key_name)))
    }
}

method! {
    /// `_apply_different_companies_constraint(self)` (account_merge_wizard.py:326):
    /// set `info` on wizard lines if an account cannot be merged because it
    /// belongs to the same company as another account.
    ///
    /// If users want to do that, they should mass-edit the account on the
    /// journal items.
    ///
    /// The wizard lines in `self` should have the same `grouping_key`.
    pub async fn _apply_different_companies_constraint(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut companies_seen = recs.model("res.company");
        // `account_belonging_to_company` — Python keys it by recordsets; the
        // port keys it by the company id
        let mut account_belonging_to_company: Vec<(i64, Records)> = Vec::new();
        for wizard_line in recs.iter() {
            if wizard_line.get("is_selected").await?.is_truthy() && !wizard_line.get("info").await?.is_truthy() {
                let company_ids = wizard_line.recs("company_ids").await?.with_prefetch(None);
                let shared_companies = company_ids.intersect(&companies_seen)?;
                if !shared_companies.is_empty() {
                    let shared_id = shared_companies.at(0)?.id()?.as_i64().unwrap_or(0);
                    let account = account_belonging_to_company
                        .iter()
                        .find(|(id, _)| *id == shared_id)
                        .map(|(_, account)| account.clone())
                        .ok_or_else(|| OdooError::internal(format!("KeyError: {shared_id}")))?;
                    wizard_line
                        .set(
                            "info",
                            Value::from(format!("Belongs to the same company as {}.", account.get("display_name").await?.to_string())),
                        )
                        .await?;
                } else {
                    companies_seen = companies_seen.union_one(&company_ids)?;
                    for company in company_ids.iter() {
                        let company_id = company.id()?.as_i64().unwrap_or(0);
                        if !account_belonging_to_company.iter().any(|(id, _)| *id == company_id) {
                            account_belonging_to_company.push((company_id, wizard_line.recs("account_id").await?));
                        }
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_apply_hashed_moves_constraint(self)` (account_merge_wizard.py:349):
    /// set `info` on wizard lines if an account cannot be merged because it
    /// has hashed entries.
    ///
    /// If there are hashed entries in an account, then the merge must preserve
    /// that account's ID. So we cannot merge two accounts that contain hashed
    /// entries.
    ///
    /// The wizard lines in `self` should have the same `grouping_key`.
    pub async fn _apply_hashed_moves_constraint(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut account_to_merge_into: Option<Records> = None;
        for wizard_line in recs.iter() {
            if wizard_line.get("is_selected").await?.is_truthy()
                && !wizard_line.get("info").await?.is_truthy()
                && wizard_line.get("account_has_hashed_entries").await?.is_truthy()
            {
                if account_to_merge_into.is_none() {
                    account_to_merge_into = Some(wizard_line.recs("account_id").await?);
                } else {
                    let into = account_to_merge_into.as_ref().expect("checked above");
                    wizard_line
                        .set(
                            "info",
                            Value::from(format!(
                                "Contains hashed entries, but {} also has hashed entries.",
                                into.get("display_name").await?.to_string()
                            )),
                        )
                        .await?;
                }
            }
        }
        Ok(Ret::None)
    }
}
