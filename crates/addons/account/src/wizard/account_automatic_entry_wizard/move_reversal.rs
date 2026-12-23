//! Port of `odoo/addons/account/wizard/account_move_reversal.py` (unit
//! account-wiz-account_automatic_entry_wizard): the methods of
//! `AccountMoveReversal` (`account.move.reversal`), the wizard that cancels an
//! account move by reversing it.

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{
    call_recs, command_link, ids_list_value_of, ids_of_value, m2o_id_value, percent_substitute,
    percent_substitute_pos, py_and, py_or, rec_ids_value_of, ret_object, ret_value, unique_recs,
};

// ---------------------------------------------------------------------------
// The `date` default.
// ---------------------------------------------------------------------------

method! {
    /// The `date` default (Python: `default=fields.Date.context_today`,
    /// account_move_reversal.py:17): the current date in the user's timezone.
    pub async fn _default_reversal_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Value::from(date_context_today(recs, None).await?).into())
    }
}

// ---------------------------------------------------------------------------
// COMPUTE METHODS
// ---------------------------------------------------------------------------

method! {
    /// `_compute_journal_id(self)` (account_move_reversal.py:38),
    /// `@api.depends('move_ids')`.
    pub async fn reversal_compute_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let journal = record.recs("journal_id").await?;
            if !journal.is_empty() {
                record.set("journal_id", m2o_id_value(&journal)).await?;
            } else {
                let journals = unique_recs(&record.recs("move_ids").await?.recs("journal_id").await?)
                    .filtered(|x| Box::pin(async move { Ok(x.get("active").await?.is_truthy()) }))
                    .await?;
                let value = if journals.is_empty() { Value::Null } else { m2o_id_value(&journals.at(0)?) };
                record.set("journal_id", value).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_available_journal_ids(self)` (account_move_reversal.py:47),
    /// `@api.depends('move_ids')`.
    pub async fn _compute_available_journal_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // `self.env['account.journal']._check_company_domain(record.company_id)`
            let check_domain = ret_value(
                recs.model("account.journal")
                    .call("_check_company_domain", &[rec_ids_value_of(&record.recs("company_id").await?)?], &Object::new())
                    .await?,
                "account.journal._check_company_domain",
            )?;
            let empty = Vec::new();
            let mut domain = check_domain.as_slice().unwrap_or(&empty).to_vec();
            let move_ids = record.recs("move_ids").await?;
            if !move_ids.is_empty() {
                let types = move_ids.recs("journal_id").await?.mapped("type").await?;
                domain.push(v!(["type", "in", Value::from_vec(types)]));
            }
            let journals = recs.model("account.journal").search(&Value::from_vec(domain), 0, None, None).await?;
            record
                .set("available_journal_ids", Value::from_vec(ids_list_value_of(&journals)))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_journal_type(self)` (account_move_reversal.py:60),
    /// `@api.constrains('journal_id', 'move_ids')`.
    pub async fn _check_journal_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let move_ids = record.recs("move_ids").await?;
            if !move_ids.is_empty() {
                let journal_type = record.recs("journal_id").await?.get("type").await?;
                let types = move_ids.recs("journal_id").await?.mapped("type").await?;
                let found = types.iter().any(|value| value.py_eq(&journal_type));
                if !found {
                    return Err(OdooError::user("Journal should be the same type as the reversed entry."));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `default_get(self, fields)` (account_move_reversal.py:66),
    /// `@api.model` — extends 'base'.
    pub async fn reversal_default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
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
        // `move_ids = self.env['account.move'].browse(self.env.context['active_ids'])
        //  if self.env.context.get('active_model') == 'account.move' else self.env['account.move']`
        let move_ids = if recs.env().context().get("active_model").map(Value::to_string).as_deref() == Some("account.move") {
            let active_ids = recs.env().context().req("active_ids")?.clone();
            recs.model("account.move").browse(ids_of_value(&active_ids))
        } else {
            recs.model("account.move")
        };
        let move_ids = move_ids.with_prefetch(None);

        // `move_ids.company_id` — the multi many2one read (no duplicates)
        if unique_recs(&move_ids.recs("company_id").await?).len() > 1 {
            return Err(OdooError::user("All selected moves for reversal must belong to the same company."));
        }
        for move_ in move_ids.iter() {
            if move_.get("state").await? != v!("posted") {
                return Err(OdooError::user("To reverse a journal entry, it has to be posted first."));
            }
        }
        if fields.iter().any(|name| name == "company_id") {
            // `move_ids.company_id.id or self.env.company.id`
            let company_id = py_or(
                &m2o_id_value(&unique_recs(&move_ids.recs("company_id").await?)),
                &m2o_id_value(&recs.env().company().await?),
            );
            res.insert("company_id".to_string(), company_id);
        }
        if fields.iter().any(|name| name == "move_ids") {
            res.insert(
                "move_ids".to_string(),
                Value::from_vec([Value::Tuple(vec![v!(6), v!(0), Value::from_vec(ids_list_value_of(&move_ids))])]),
            );
        }
        Ok(Ret::Value(Value::Object(res)))
    }
}

method! {
    /// `_compute_from_moves(self)` (account_move_reversal.py:84),
    /// `@api.depends('move_ids')`.
    pub async fn _compute_from_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let move_ids = record.recs("move_ids").await?.origin().with_prefetch(None);
            // `len(move_ids) == 1 and move_ids.amount_residual or 0`
            let residual = if move_ids.len() == 1 { move_ids.get("amount_residual").await? } else { v!(0) };
            record.set("residual", residual).await?;
            // `len(move_ids.currency_id) == 1 and move_ids.currency_id or False`
            // — the multi many2one read (no duplicates)
            let currencies = unique_recs(&move_ids.recs("currency_id").await?);
            let currency = if currencies.len() == 1 { m2o_id_value(&currencies) } else { Value::Bool(false) };
            record.set("currency_id", currency).await?;
            let move_type = if move_ids.len() == 1 {
                move_ids.get("move_type").await?
            } else {
                let mut all_entry = true;
                let mut any_invoice = false;
                for move_ in move_ids.iter() {
                    let value = move_.get("move_type").await?;
                    if value != v!("entry") {
                        all_entry = false;
                    }
                    if value == v!("in_invoice") || value == v!("out_invoice") {
                        any_invoice = true;
                    }
                }
                if all_entry {
                    v!("entry")
                } else if any_invoice {
                    v!("some_invoice")
                } else {
                    Value::Bool(false)
                }
            };
            record.set("move_type", move_type).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// BUSINESS METHODS
// ---------------------------------------------------------------------------

method! {
    /// `_prepare_default_reversal(self, move)` (account_move_reversal.py:96):
    /// the default values of the reversal of ``move``.
    pub async fn _prepare_default_reversal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_ids: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        let move_ = recs.model("account.move").browse(ids_of_value(&move_ids));
        let reverse_date = recs.get("date").await?;
        let payment_term = move_.recs("invoice_payment_term_id").await?;
        let mixed_payment_term = if payment_term.get("early_pay_discount_computation").await? == v!("mixed") {
            m2o_id_value(&payment_term)
        } else {
            Value::Null
        };
        // `lang = move.partner_id.lang or self.env.lang` — the port keeps the
        // English source term (the translations are data; `env._` returns it)
        let reason = recs.get("reason").await?;
        let ref_ = if reason.is_truthy() {
            percent_substitute(
                "Reversal of: %(move_name)s, %(reason)s",
                &[("move_name", move_.get("name").await?.to_string()), ("reason", reason.to_string())],
            )?
        } else {
            percent_substitute_pos("Reversal of: %s", &[move_.get("name").await?.to_string()])?
        };
        let is_invoice = ret_value(
            move_.call("is_invoice", &[], &vals! {"include_receipts": true}).await?,
            "account.move.is_invoice",
        )?;
        let mut vals = Object::new();
        vals.insert("ref".to_string(), Value::from(ref_));
        vals.insert("date".to_string(), reverse_date.clone());
        vals.insert("invoice_date_due".to_string(), reverse_date.clone());
        // `move.is_invoice(include_receipts=True) and (self.date or move.date) or False`
        vals.insert(
            "invoice_date".to_string(),
            py_and(&is_invoice, &py_or(&recs.get("date").await?, &move_.get("date").await?)),
        );
        vals.insert("journal_id".to_string(), m2o_id_value(&recs.recs("journal_id").await?));
        vals.insert("invoice_payment_term_id".to_string(), mixed_payment_term);
        vals.insert("invoice_user_id".to_string(), m2o_id_value(&move_.recs("invoice_user_id").await?));
        // `'at_date' if reverse_date > fields.Date.context_today(self) else 'no'`
        let today = Value::from(date_context_today(recs, None).await?);
        let auto_post = match (reverse_date.as_date(), today.as_date()) {
            (Some(reverse), Some(today)) if reverse > today => v!("at_date"),
            (Some(_), Some(_)) => v!("no"),
            _ => {
                return Err(OdooError::internal(
                    "'<' not supported between instances of 'bool' and 'datetime.date'",
                ));
            }
        };
        vals.insert("auto_post".to_string(), auto_post);
        vals.insert("invoice_origin".to_string(), move_.get("invoice_origin").await?);
        vals.insert("invoice_currency_rate".to_string(), move_.get("invoice_currency_rate").await?);
        Ok(Ret::Value(Value::Object(vals)))
    }
}

method! {
    /// `reverse_moves(self, is_modify=False)` (account_move_reversal.py:115):
    /// create the reversal moves of the selected moves.
    pub async fn reverse_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let is_modify: bool = p.get("is_modify", false)?;
        p.done()?;
        recs.ensure_one()?;
        let moves = recs.recs("move_ids").await?.with_prefetch(None);

        // Create default values.
        let mut default_values_list: Vec<Object> = Vec::new();
        for move_ in moves.iter() {
            let mut default_vals = Object::new();
            // Resets the partner_bank_id as we'll force its recomputation
            default_vals.insert("partner_bank_id".to_string(), Value::Bool(false));
            let prepared = ret_object(
                recs.call("_prepare_default_reversal", &[rec_ids_value_of(&move_)?], &Object::new()).await?,
                "_prepare_default_reversal",
            )?;
            for (key, value) in prepared {
                default_vals.insert(key, value);
            }
            default_values_list.push(default_vals);
        }

        // Moves to be cancelled by the reverses, then the others.
        let mut batches: Vec<(Records, Vec<Object>, bool)> = vec![
            (recs.model("account.move"), Vec::new(), true),
            (recs.model("account.move"), Vec::new(), false),
        ];
        for (move_, default_vals) in moves.iter().zip(default_values_list.iter()) {
            // `default_vals.get('auto_post') != 'no'`
            let is_auto_post = default_vals.get("auto_post").map(|value| *value != v!("no")).unwrap_or(true);
            let is_cancel_needed = !is_auto_post && (is_modify || recs.get("move_type").await? == v!("entry"));
            let batch_index = if is_cancel_needed { 0 } else { 1 };
            batches[batch_index].0 = batches[batch_index].0.union_one(&move_)?;
            batches[batch_index].1.push(default_vals.clone());
        }

        // Handle reverse method.
        let mut moves_to_redirect = recs.model("account.move");
        for (batch_moves, default_values_list, is_cancel_needed) in batches {
            let batch_moves = batch_moves.with_prefetch(None);
            let default_values: Vec<Value> = default_values_list.into_iter().map(Value::Object).collect();
            let new_moves = call_recs(
                batch_moves
                    .with_context(vals! {"mail_notrack": true})
                    .call(
                        "_reverse_moves",
                        &[Value::from_vec(default_values)],
                        &vals! {"cancel": is_cancel_needed},
                    )
                    .await?,
                &recs.model("account.move"),
            );
            new_moves.call("_compute_partner_bank_id", &[], &Object::new()).await?;
            // `moves._message_log_batch(bodies={move.id: ... for move, reverse in
            //  zip(moves, new_moves)})` — the bodies dict is keyed by move id
            // (the string keys of the port's `Value` objects)
            let mut bodies = Object::new();
            for (move_, reverse) in batch_moves.iter().zip(new_moves.iter()) {
                let reverse_name = reverse.get("name").await?;
                let body = if reverse_name.is_truthy() && reverse_name != v!("/") {
                    let link = ret_value(
                        reverse.call("_get_html_link", &[], &vals! {"title": reverse_name.clone()}).await?,
                        "mail.thread._get_html_link",
                    )?;
                    percent_substitute_pos("This entry has been reversed by %s", &[link.to_string()])?
                } else {
                    let link = ret_value(
                        reverse.call("_get_html_link", &[], &vals! {"title": "reversed"}).await?,
                        "mail.thread._get_html_link",
                    )?;
                    percent_substitute_pos("This entry has been %s", &[link.to_string()])?
                };
                bodies.insert(move_.id()?.to_value().to_string(), Value::from(body));
            }
            let mut kwargs = Object::new();
            kwargs.insert("bodies".to_string(), Value::Object(bodies));
            batch_moves.call("_message_log_batch", &[], &kwargs).await?;

            if is_modify {
                let mut moves_vals_list: Vec<Object> = Vec::new();
                for move_ in batch_moves.with_context(vals! {"include_business_fields": true}).iter() {
                    let defaults = ret_object(
                        recs.call("_modify_default_reverse_values", &[rec_ids_value_of(&move_)?], &Object::new()).await?,
                        "_modify_default_reverse_values",
                    )?;
                    let copy = move_.copy_data(Some(defaults)).await?;
                    let mut data = copy
                        .into_iter()
                        .next()
                        .and_then(|data| data)
                        .ok_or_else(|| OdooError::internal("copy_data returned no values"))?;
                    // `[line for line in data['line_ids'] if line[2]['display_type'] in
                    //  ('product', 'line_section', 'line_subsection', 'line_note')]`
                    let mut line_ids: Vec<Value> = Vec::new();
                    for line in data.get("line_ids").and_then(Value::as_slice).unwrap_or(&[]) {
                        let line_items = line.as_slice().unwrap_or(&[]);
                        let values = line_items.get(2).ok_or_else(|| {
                            OdooError::internal("TypeError: the line command carries no values")
                        })?;
                        let display_type = values
                            .as_object()
                            .and_then(|object| object.get("display_type"))
                            .cloned()
                            .ok_or_else(|| {
                                OdooError::internal("TypeError: the line command values carry no display_type")
                            })?;
                        if display_type == v!("product")
                            || display_type == v!("line_section")
                            || display_type == v!("line_subsection")
                            || display_type == v!("line_note")
                        {
                            line_ids.push(line.clone());
                        }
                    }
                    data.insert("line_ids".to_string(), Value::from_vec(line_ids));
                    moves_vals_list.push(data);
                }
                let new_moves = recs.model("account.move").create(moves_vals_list).await?;
                new_moves.call("_compute_partner_bank_id", &[], &Object::new()).await?;
                moves_to_redirect = moves_to_redirect.union_one(&new_moves)?;
            } else {
                moves_to_redirect = moves_to_redirect.union_one(&new_moves)?;
            }
        }

        recs.set("new_move_ids", Value::from_vec(ids_list_value_of(&moves_to_redirect))).await?;

        // Create action.
        let mut action = Object::new();
        action.insert("name".to_string(), v!("Reverse Moves"));
        action.insert("type".to_string(), v!("ir.actions.act_window"));
        action.insert("res_model".to_string(), v!("account.move"));
        if moves_to_redirect.len() == 1 {
            action.insert("view_mode".to_string(), v!("form"));
            action.insert("res_id".to_string(), m2o_id_value(&moves_to_redirect));
            action.insert(
                "context".to_string(),
                v!({"default_move_type": moves_to_redirect.get("move_type").await?}),
            );
        } else {
            action.insert("view_mode".to_string(), v!("list,form"));
            action.insert(
                "domain".to_string(),
                v!([v!(["id", "in", Value::from_vec(ids_list_value_of(&moves_to_redirect))])]),
            );
            // `if len(set(moves_to_redirect.mapped('move_type'))) == 1`
            let types = moves_to_redirect.mapped("move_type").await?;
            let mut unique: Vec<Value> = Vec::new();
            for value in &types {
                if !unique.iter().any(|seen| seen.py_eq(value)) {
                    unique.push(value.clone());
                }
            }
            if unique.len() == 1 {
                action.insert("context".to_string(), v!({"default_move_type": unique.pop().expect("len == 1")}));
            }
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `refund_moves(self)` (account_move_reversal.py:190).
    pub async fn refund_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("reverse_moves", &[], &vals! {"is_modify": false}).await
    }
}

method! {
    /// `modify_moves(self)` (account_move_reversal.py:193).
    pub async fn modify_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("reverse_moves", &[], &vals! {"is_modify": true}).await
    }
}

method! {
    /// `_modify_default_reverse_values(self, origin_move)` (account_move_reversal.py:196):
    /// the default values of the modified move created from ``origin_move``.
    pub async fn _modify_default_reverse_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let origin_move_ids: Value = p.get("origin_move", Value::Bool(false))?;
        p.done()?;
        let origin_move = recs.model("account.move").browse(ids_of_value(&origin_move_ids));
        let mut data = Object::new();
        data.insert("date".to_string(), recs.get("date").await?);
        data.insert("invoice_origin".to_string(), origin_move.get("invoice_origin").await?);

        // if has vendor attachment, keep it
        if origin_move.get("move_type").await?.to_string().starts_with("in_")
            && !origin_move.recs("message_main_attachment_id").await?.is_empty()
        {
            // `origin_move.message_main_attachment_id.copy({'res_id': False})`
            let new_attachment = call_recs(
                origin_move
                    .recs("message_main_attachment_id")
                    .await?
                    .call("copy", &[Value::Object(vals! {"res_id": false})], &Object::new())
                    .await?,
                &recs.model("ir.attachment"),
            );
            let new_id = new_attachment.id()?.to_value();
            data.insert("message_main_attachment_id".to_string(), new_id.clone());
            data.insert(
                "attachment_ids".to_string(),
                Value::from_vec([command_link(new_id.as_i64().unwrap_or(0))]),
            );
        }
        Ok(Ret::Value(Value::Object(data)))
    }
}
